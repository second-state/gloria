//! WebAssembly (docs/js-engine-design.md, section 5c): the rules of this engine, the limits, and hostile modules. The
//! tests of the specification are in `wasm_spec.rs`. The modules are in the text form that `wasm/wat.js` reads.

use gloria_js::{Engine, EngineError, RunState, Value};

/// An engine with `wat`, `instance(text, imports)`, and `error(f)`, which gives the error of a function as text.
fn engine() -> Engine {
    let mut e = Engine::new();
    e.eval_script(include_str!("wasm/wat.js")).expect("wat.js");
    e.eval_script(
        "var instance = (text, imports) => new WebAssembly.Instance(new WebAssembly.Module(wat(text)), imports).exports;
         var error = f => { try { return 'no error: ' + f() } catch (e) { return e instanceof Error ? e.name + ': ' + e.message : 'thrown: ' + String(e) } };",
    )
    .expect("the helpers");
    e
}

fn run(e: &mut Engine, script: &str) -> String {
    let out = e.eval_script(script).unwrap_or_else(|error| panic!("{script}: {error:?}"));
    e.run_jobs().unwrap_or_else(|error| panic!("a job of {script}: {error:?}"));
    out
}

/// Run `f` on a thread with a stack of `bytes`.
fn with_stack(bytes: usize, f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(bytes).spawn(f).expect("a thread").join().expect("the thread ended");
}

/// A stack for the default budget of an engine.
const SMALL: usize = if cfg!(debug_assertions) { 2 << 20 } else { 512 << 10 };

// ---- The API ----

/// `api.txt` has the output of Chrome 159 for the same script.
#[test]
fn the_names_and_the_errors_are_the_ones_of_chrome() {
    // Suspending a stack and shared memories are not implemented. The streaming functions need a host. The other lines
    // have a different text, or a memory that is larger than the largest buffer.
    let other = ["Suspend", "promising", "Streaming", "shared:true", "65536", "exnref", "b.resize(70000)", "b.resize(0)", ".length !!", ".exports !!", ".value=1", "Exception() !!"];
    let lines = |text: &str| text.lines().filter(|l| !other.iter().any(|o| l.contains(o))).map(str::to_string).collect::<Vec<_>>();
    let ours = lines(&run(&mut engine(), include_str!("wasm/api.js")));
    let chrome = lines(include_str!("wasm/api.txt"));
    for (ours, chrome) in ours.iter().zip(&chrome) {
        assert_eq!(ours, chrome);
    }
    assert_eq!(ours.len(), chrome.len());
}

#[test]
fn values_go_through_a_call() {
    let mut e = engine();
    run(
        &mut e,
        "var got; var x = instance(`(module
           (func $f (import 'm' 'f') (param i32 i64 f32 f64 externref) (result i32 i64 f32 f64 externref))
           (func (export 'g') (param i32 i64 f32 f64 externref) (result i32 i64 f32 f64 externref)
             (call $f (local.get 0) (local.get 1) (local.get 2) (local.get 3) (local.get 4))))`.replaceAll(\"'\", '\"'),
           { m: { f(...a) { got = a; return a } } })",
    );
    assert_eq!(run(&mut e, "var o = {}; var r = x.g(2 ** 32 + 7, -1n, 0.1, NaN, o); [r.slice(0, 4).map(String), r[4] === o, got.length, got[4] === o].join()"), "7,-1,0.10000000149011612,NaN,true,5,true");
    assert_eq!(run(&mut e, "error(() => x.g(1, 1))"), "TypeError: Cannot convert 1 to a BigInt");
    // The result of a function with more than one result is an iterable.
    assert_eq!(run(&mut e, "var y = instance('(module (func (import \"m\" \"f\") (param i32 i64 f32 f64 externref) (result i32 i64 f32 f64 externref)) (func (export \"g\") (result i32 i64 f32 f64 externref) (call 0 (i32.const 1) (i64.const 2) (f32.const 3) (f64.const 4) (ref.null extern))))', { m: { f: () => 1 } }); error(y.g)"), "TypeError: multi-return value must be iterable");
}

#[test]
fn a_function_has_one_object() {
    let mut e = engine();
    run(
        &mut e,
        r#"var a = instance(`(module (table (export "t") 4 funcref) (func $f (export "f") (param i32 i32) (result i32) (i32.sub (local.get 0) (local.get 1))) (func (export "h") (result funcref) (ref.func $f)) (elem (i32.const 1) $f))`);
           var b = instance(`(module (func $f (import "a" "f") (param i32 i32) (result i32)) (func (export "g") (result funcref) (ref.func $f)) (table 1 funcref) (elem (i32.const 0) $f))`, { a })"#,
    );
    assert_eq!(run(&mut e, "[a.t.get(1) === a.f, b.g() === a.f, a.h() === a.f, a.f.name, a.f.length, a.f(5, 3), 'prototype' in a.f, a.t.get(0)].join()"), "true,true,true,0,2,2,false,");
    assert_eq!(run(&mut e, "error(() => new a.f())"), "TypeError: function is not a constructor");
    // A JavaScript function is not a reference to a function.
    assert_eq!(run(&mut e, "error(() => a.t.set(0, () => 1)).split(':')[0]"), "TypeError");
}

#[test]
fn the_buffer_is_the_memory() {
    let mut e = engine();
    run(
        &mut e,
        r#"var m = instance(`(module (memory (export "memory") 1 4)
             (func (export "read") (param i32) (result i32) (i32.load (local.get 0)))
             (func (export "grow") (param i32) (result i32) (memory.grow (local.get 0)))
             (func (export "far") (result i32) (i32.store (i32.const 131068) (i32.const 77)) (i32.load (i32.const 131068))))`);
           var view = new Int32Array(m.memory.buffer);"#,
    );
    assert_eq!(run(&mut e, "view[3] = 99; [m.read(12), m.memory.buffer === view.buffer].join()"), "99,true");
    assert_eq!(run(&mut e, "error(() => m.read(65533))"), "RuntimeError: memory access out of bounds");
    // The memory moves to a new buffer, and the old one is detached.
    assert_eq!(run(&mut e, "[m.grow(1), view.length, view.buffer.detached, m.memory.buffer.byteLength, m.read(12), m.far()].join()"), "1,0,true,131072,99,77");
    assert_eq!(run(&mut e, "[m.grow(3), m.grow(2), m.grow(1), m.memory.buffer.byteLength].join()"), "-1,2,-1,262144");
    assert_eq!(run(&mut e, "[error(() => m.memory.buffer.transfer()), error(() => m.memory.buffer.transferToFixedLength()), m.read(12)].join().replaceAll(/:[^,]*/g, '')"), "TypeError,TypeError,99");
    // A resizable buffer stays, also when the module changes the size.
    run(&mut e, r#"m = instance(`(module (memory (export "memory") 1 4) (func (export "grow") (param i32) (result i32) (memory.grow (local.get 0))) (func (export "read") (param i32) (result i32) (i32.load (local.get 0))))`); var r = m.memory.toResizableBuffer(); view = new Int32Array(r)"#);
    assert_eq!(run(&mut e, "view[1] = 5; m.grow(1); r.resize(196608); view[40000] = 6; [m.memory.buffer === r, view.length, m.read(4), m.read(160000), m.memory.grow(0)].join()"), "true,49152,5,6,3");
}

#[test]
fn an_exception_goes_through_the_two_languages() {
    let mut e = engine();
    run(
        &mut e,
        r#"var tag = new WebAssembly.Tag({ parameters: ['i32', 'externref'] });
           var x = instance(`(module
             (func $js (import "m" "js") (param i32) (result i32))
             (tag $t (import "m" "tag") (param i32 externref))
             (tag $any (import "m" "any") (param externref))
             (func (export "throw") (param i32 externref) (throw $t (local.get 0) (local.get 1)))
             (func $catch (export "catch") (param i32) (result i32 externref)
               (block $done (result i32 externref)
                 (try_table (catch $t $done) (return (call $js (local.get 0)) (ref.null extern)))
                 (unreachable)))
             (func (export "value") (param i32) (result externref)
               (block $done (result externref)
                 (try_table (catch $any $done) (drop (call $js (local.get 0))))
                 (ref.null extern)))
             (func (export "all") (param i32) (result i32)
               (block $done
                 (try_table (catch_all $done) (return (call $js (local.get 0)))))
               (i32.const -1)))`, { m: { js(n) { return actions[n]() }, tag, any: WebAssembly.JSTag } });
           var o = {};
           var actions = [() => 3, () => { throw o }, () => x.throw(8, o), () => { throw new WebAssembly.Exception(tag, [9, o]) }, () => x.trap()];"#,
    );
    assert_eq!(run(&mut e, "try { x.throw(4, o) } catch (e) { [e instanceof WebAssembly.Exception, e instanceof Error, e.is(tag), e.getArg(tag, 0), e.getArg(tag, 1) === o].join() }"), "true,false,true,4,true");
    assert_eq!(run(&mut e, "[x.catch(0)[0], x.catch(2)[0], x.catch(3)[0], x.catch(3)[1] === o].join()"), "3,8,9,true");
    assert_eq!(run(&mut e, "try { x.catch(1) } catch (e) { e === o }"), "true");
    assert_eq!(run(&mut e, "[x.value(1) === o, x.all(0), x.all(1), x.all(2)].join()"), "true,3,-1,-1");
    // A trap is not an exception of WebAssembly: no handler of a module takes it, also after a function of a script.
    run(&mut e, r#"var y = instance(`(module (func $trap (export "trap") (unreachable)) (func (export "all") (block $done (try_table (catch_all $done) (call $trap)))))`)"#);
    assert_eq!(run(&mut e, "error(y.all)"), "RuntimeError: unreachable");
    run(&mut e, "actions[4] = () => { try { y.trap() } catch (e) { throw e } }; actions[5] = () => { throw new WebAssembly.RuntimeError('mine') }");
    assert_eq!(run(&mut e, "[error(() => x.all(4)), x.all(5)].join()"), "RuntimeError: unreachable,-1");
}

#[test]
fn the_promises_have_the_order_of_the_specification() {
    let mut e = engine();
    run(
        &mut e,
        r#"var log = []; var bytes = wat(`(module (import))`.replace('(import)', '(func (import "m" "f")) (func (export "g") (call 0))'));
           WebAssembly.compile(bytes).then(m => log.push(m instanceof WebAssembly.Module));
           WebAssembly.instantiate(bytes, { m: { f() { log.push('called') } } }).then(r => { log.push(Object.keys(r).join()); r.instance.exports.g() });
           WebAssembly.instantiate(new WebAssembly.Module(bytes), { m: { f() {} } }).then(r => log.push(r instanceof WebAssembly.Instance));
           WebAssembly.compile(new Uint8Array(3)).catch(e => log.push(e.name));
           WebAssembly.compile(1).catch(e => log.push(e.name));
           WebAssembly.instantiate(bytes).catch(e => log.push(e.name));
           WebAssembly.instantiate(bytes, { m: {} }).catch(e => log.push(e.name));
           bytes.fill(0); log.push('end');"#,
    );
    assert_eq!(run(&mut e, "log.sort().join()"), "CompileError,LinkError,TypeError,TypeError,called,end,module,instance,true,true");
}

#[test]
fn a_realm_has_its_own_interface() {
    let mut e = engine();
    e.install_test_host();
    assert_eq!(
        run(
            &mut e,
            r#"var other = $262.createRealm().global; var W = other.WebAssembly;
               var f = new W.Instance(new W.Module(wat(`(module (memory 1) (func (export "f") (result i32) (i32.load (i32.const -1))))`))).exports.f;
               var out = [W !== WebAssembly, f instanceof other.Function, f instanceof Function];
               try { f() } catch (e) { out.push(e instanceof W.RuntimeError, e instanceof WebAssembly.RuntimeError) }
               // A module of one realm is a module in the other one.
               out.push(new WebAssembly.Instance(new W.Module(wat('(module)'))) instanceof WebAssembly.Instance);
               out.join()"#
        ),
        "true,true,false,true,false,true"
    );
}

/// The object `WebAssembly` is made at the first read. Trusted code does not see what a script changed in it.
#[test]
fn the_interface_is_guarded() {
    let mut e = Engine::new();
    e.vm().eval_trusted_script("globalThis.host = () => { const m = new WebAssembly.Memory({ initial: 2 }); m.grow(1); return [m.buffer.byteLength, typeof WebAssembly.Module.exports].join(); };", "").map_err(|_| "the trusted script").unwrap();
    e.vm().guard_realm();
    assert_eq!(run(&mut e, "WebAssembly.Memory.prototype.grow = () => { throw 1 }; Object.defineProperty(WebAssembly.Memory.prototype, 'buffer', { get() { throw 2 } }); WebAssembly.Module.exports = 5; host()"), "196608,function");
    assert_eq!(run(&mut e, "WebAssembly = 7; host() + WebAssembly"), "196608,function7");
}

// ---- The engine ----

#[test]
fn the_collector_sees_each_reference() {
    let mut e = engine();
    run(
        &mut e,
        r#"var x = instance(`(module
             (func $gc (import "m" "gc"))
             (func $new (import "m" "new") (param i32) (result externref))
             (func $check (import "m" "check") (param externref i32))
             (tag $t (param externref))
             (table $t 2 10 externref)
             (global $g (mut externref) (ref.null extern))
             (func (export "run") (local $a externref)
               (local.set $a (call $new (i32.const 1)))
               (global.set $g (call $new (i32.const 2)))
               (table.set $t (i32.const 1) (call $new (i32.const 3)))
               (drop (table.grow $t (call $new (i32.const 4)) (i32.const 2)))
               (call $check (block $e (result externref)
                   (try_table (catch $t $e) (throw $t (call $new (i32.const 5))))
                   (unreachable)) (i32.const 5))
               (call $gc)
               (call $check (local.get $a) (i32.const 1))
               (call $check (global.get $g) (i32.const 2))
               (call $check (table.get $t (i32.const 1)) (i32.const 3))
               (call $check (table.get $t (i32.const 3)) (i32.const 4))))`,
             { m: { gc() { for (let i = 0; i < 20000; i++) [i, 'text' + i] }, new: n => ({ n: 'object ' + n }), check(o, n) { if (o.n !== 'object ' + n) throw new Error('lost ' + n) } } });"#,
    );
    for interval in [0, 1] {
        e.set_gc_stress(interval);
        for _ in 0..3 {
            assert_eq!(run(&mut e, "x.run()"), "undefined");
            if interval == 0 {
                e.gc();
            }
        }
    }
    // An instance stays while one of its functions is in a table of another one.
    run(&mut e, r#"var t = new WebAssembly.Table({ element: 'anyfunc', initial: 1 }); instance(`(module (table (import "m" "t") 1 funcref) (memory 1) (func $f (result i32) (i32.store (i32.const 0) (i32.const 6)) (i32.load (i32.const 0))) (elem (i32.const 0) $f))`, { m: { t } }); 0"#);
    e.gc();
    assert_eq!(run(&mut e, "t.get(0)()"), "6");
}

/// The memory of an instance that nobody uses goes away, and the memory of the interpreter too.
#[test]
fn the_memory_goes_back() {
    let mut e = engine();
    let mut before = 0;
    // The first round compiles the functions that it calls, and this code stays.
    for _ in 0..2 {
        e.gc();
        before = e.heap_bytes();
        run(&mut e, r#"var x = instance(`(module (memory 64) (table 100000 funcref) (func (export "f") (nop)))`); x.f()"#);
        assert!(e.heap_bytes() > before + (64 << 16) + 800_000);
        run(&mut e, "x = null");
        e.gc();
    }
    assert!(e.heap_bytes() < before + 20_000, "{before} {}", e.heap_bytes());
}

#[test]
fn a_loop_without_an_end_stops_at_the_step_limit() {
    let mut e = engine();
    run(&mut e, r#"var x = instance(`(module (func (export "loop") (loop $l (br $l))) (func $r (export "tail") (return_call $r)))`)"#);
    // Two instances call each other, and no call returns.
    run(&mut e, r#"var t = new WebAssembly.Table({ element: 'anyfunc', initial: 2 }); for (const i of [0, 1]) Object.assign(x = { ...x }, { pair: instance(`(module (table (import "m" "t") 2 funcref) (func $f (export "pair") (return_call_indirect (i32.const ${1 - i}))) (elem (i32.const ${i}) $f))`, { m: { t } }).pair })"#);
    for f in ["loop", "tail", "pair"] {
        e.set_step_limit(3_000_000);
        assert!(matches!(e.eval_script(&format!("try {{ x.{f}() }} catch (e) {{ 'caught' }}")), Err(EngineError::StepLimit)), "{f}");
    }
    // The engine is in a usable state.
    assert_eq!(run(&mut e, "1 + 1"), "2");
}

/// A run that can suspend does not stop in a native function, and an exported function is one. The step limit counts.
#[test]
fn a_slice_waits_for_the_end_of_a_call() {
    let mut e = engine();
    run(&mut e, r#"var x = instance(`(module (func (export "sum") (param $n i32) (result i32) (local $s i32) (loop $l (local.set $s (i32.add (local.get $s) (local.get $n))) (br_if $l (local.tee $n (i32.sub (local.get $n) (i32.const 1))))) (local.get $s)))`)"#);
    e.set_slice_budget(1000);
    let mut slices = 1;
    let mut state = e.eval_script_sliced("var a = 0; for (let i = 0; i < 500; i++) a += x.sum(1000); a").expect("the run starts");
    while matches!(state, RunState::Suspended) {
        slices += 1;
        state = e.resume().expect("the run continues");
    }
    let RunState::Done(v) = state else { unreachable!() };
    assert!(v == Value::int(250_250_000), "{v:?}");
    assert!(slices > 100, "{slices}");
}

const DEEP: &str = r#"
  var x = instance(`(module
    (func $js (import "m" "js") (param i32) (result i32))
    (func $deep (export "deep") (param i32) (result i32) (i32.add (i32.const 1) (call $deep (i32.add (local.get 0) (i32.const 1)))))
    (func $both (export "both") (param i32) (result i32) (i32.add (i32.const 1) (call $js (local.get 0))))
    (func (export "caught") (result i32) (block $done (try_table (catch_all $done) (drop (call $deep (i32.const 0))))) (i32.const 5)))`,
    { m: { js: n => x.both(n + 1) } });"#;

#[test]
fn deep_calls_are_a_range_error() {
    for bytes in [SMALL, 8 << 20] {
        with_stack(bytes, move || {
            let mut e = engine();
            if bytes > SMALL {
                e.set_stack_budget(bytes - (1 << 19));
            }
            run(&mut e, DEEP);
            for _ in 0..2 {
                assert_eq!(run(&mut e, "error(() => x.deep(0))"), "RangeError: Maximum call stack size exceeded");
                assert_eq!(run(&mut e, "error(() => x.both(0))"), "RangeError: Maximum call stack size exceeded");
                // No handler of a module takes it. Chrome does the same.
                assert_eq!(run(&mut e, "error(x.caught)"), "RangeError: Maximum call stack size exceeded");
                // The start function and the conversions of an argument call too.
                assert_eq!(run(&mut e, "var again = () => +{ valueOf: again2 }; var again2 = () => x.deep({ valueOf: again }); error(again2)"), "RangeError: Maximum call stack size exceeded");
            }
        });
    }
}

// ---- The limits ----

#[test]
fn the_heap_limit_holds() {
    let mut e = engine();
    e.set_heap_limit(32 << 20);
    run(&mut e, r#"var x = instance(`(module (memory (export "m") 1) (table (export "t") 1 externref) (func (export "grow") (param i32) (result i32) (memory.grow (local.get 0))) (func (export "more") (param i32) (result i32) (table.grow (ref.null extern) (local.get 0))))`)"#);
    assert_eq!(run(&mut e, "[x.grow(600), x.grow(16), x.more(8000000), x.more(5)].join()"), "-1,1,-1,1");
    assert_eq!(run(&mut e, "[error(() => new WebAssembly.Memory({ initial: 600 })), error(() => x.m.grow(600)), error(() => x.t.grow(8000000)), error(() => new WebAssembly.Table({ element: 'externref', initial: 8000000 }))].map(x => x.split(':')[0]).join()"), "RangeError,RangeError,RangeError,RangeError");
    // Memories that nobody uses do not fill the heap.
    run(&mut e, r#"for (let i = 0; i < 200; i++) new WebAssembly.Memory({ initial: 100 }); for (let i = 0; i < 20; i++) instance(`(module (memory 100))`)"#);
    // Memories that a script keeps do. A script can catch the RangeError.
    assert_eq!(run(&mut e, "var keep = []; error(() => { for (;;) keep.push(new WebAssembly.Memory({ initial: 16 })) }).split(':')[0]"), "RangeError");
    run(&mut e, "keep = null");
    assert!(e.heap_bytes_peak() < 40 << 20, "{}", e.heap_bytes_peak());
}

/// The number as LEB128.
fn u(mut n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = n as u8 & 127;
        n >>= 7;
        out.push(if n > 0 { b | 128 } else { b });
        if n == 0 {
            return out;
        }
    }
}

fn section(id: u8, body: &[u8]) -> Vec<u8> {
    [vec![id], u(body.len() as u64), body.to_vec()].concat()
}

fn module(sections: &[Vec<u8>]) -> Vec<u8> {
    [b"\0asm\x01\0\0\0".to_vec(), sections.concat()].concat()
}

/// Give the bytes to a script as the buffer `bytes`.
fn give(e: &mut Engine, bytes: Vec<u8>) {
    let b = e.vm().new_array_buffer_from(bytes).map_err(|_| "a buffer").unwrap();
    let g = e.vm().realm_global(0).expect("the global object");
    let k = e.vm().key("bytes");
    e.vm().set(g, k, Value::obj(b), Value::obj(g)).map_err(|_| "a property").unwrap();
}

fn compile(e: &mut Engine, bytes: Vec<u8>) -> String {
    give(e, bytes);
    let valid = run(e, "WebAssembly.validate(bytes)");
    let error = run(e, "error(() => new WebAssembly.Module(bytes))");
    assert_eq!(valid == "true", error.starts_with("no error"), "{error}");
    assert!(valid == "true" || error.starts_with("CompileError: WebAssembly.Module(): "), "{error}");
    error
}

#[test]
fn a_count_that_lies_is_an_error() {
    let mut e = engine();
    e.set_heap_limit(64 << 20);
    let huge = u(u32::MAX as u64);
    for id in 1..=13 {
        for count in [huge.clone(), u(900_000), u(9_000_000)] {
            let error = compile(&mut e, module(&[section(id, &count)]));
            assert!(error.starts_with("CompileError"), "section {id}: {error}");
        }
        // The section says that it is longer than the module.
        compile(&mut e, [module(&[]), vec![id], huge.clone(), vec![1, 2, 3]].concat());
    }
    // Numbers that do not end, and numbers with too many bits.
    for n in [vec![0x80], vec![0xff; 9], vec![0x80, 0x80, 0x80, 0x80, 0x80, 0], vec![0xff, 0xff, 0xff, 0xff, 0x7f]] {
        compile(&mut e, [module(&[]), vec![1], n.clone()].concat());
        compile(&mut e, module(&[section(1, &n)]));
    }
    // Many locals in few bytes: the limit is for one function, and the work for all functions.
    let t = section(1, &[1, 0x60, 0, 0]);
    let one = |n: u64| [vec![1], u(n), vec![0x7f, 11]].concat();
    let body = |b: Vec<u8>| [u(b.len() as u64), b].concat();
    assert!(compile(&mut e, module(&[t.clone(), section(3, &[1, 0]), section(10, &[vec![1], body(one(50_001))].concat())])).contains("local count too large"));
    let n = 20_000;
    let many = module(&[t, section(3, &[u(n), vec![0; n as usize]].concat()), section(10, &[u(n), body(one(50_000)).repeat(n as usize)].concat())]);
    assert!(compile(&mut e, many).contains("too many"));
}

/// A block type with 1000 results makes a branch of two bytes expensive.
#[test]
fn the_work_for_block_types_has_a_limit() {
    let mut e = engine();
    e.set_heap_limit(256 << 20);
    let types = section(1, &[vec![2, 0x60, 0, 0, 0x60, 0], u(1000), vec![0x7f; 1000]].concat());
    // The block gives 1000 results, and each `br_if 0` checks and moves them.
    let mut body = vec![0, 0x02, 1];
    body.extend([0x41, 0].repeat(1001));
    body.extend([0x41, 0, 0x0d, 0].repeat(300_000));
    body.extend([11, 0x00, 11]);
    let code = section(10, &[vec![1], u(body.len() as u64), body].concat());
    let error = compile(&mut e, module(&[types, section(3, &[1, 0]), code]));
    assert!(error.contains("too many parameters and results"), "{error}");
}

#[test]
fn deep_blocks_are_not_recursion() {
    with_stack(SMALL, || {
        let mut e = engine();
        for n in [100_000, 600_000] {
            let mut body = vec![0];
            body.extend([0x02, 0x40].repeat(n));
            body.extend(vec![11; n + 1]);
            let m = module(&[section(1, &[1, 0x60, 0, 0]), section(3, &[1, 0]), section(7, &[1, 1, b'f', 0, 0]), section(10, &[vec![1], u(body.len() as u64), body].concat())]);
            let error = compile(&mut e, m);
            assert_eq!(error.starts_with("no error"), n == 100_000, "{error}");
        }
        give(&mut e, vec![]);
    });
}

const SAMPLES: &str = r#"[
  `(module (func $fib (export "f") (param $n i32) (result i32) (if (result i32) (i32.lt_s (local.get $n) (i32.const 2)) (then (local.get $n)) (else (i32.add (call $fib (i32.sub (local.get $n) (i32.const 1))) (call $fib (i32.sub (local.get $n) (i32.const 2))))))))`,
  `(module (func $js (import "m" "f") (param i32) (result i32)) (tag $t (param i32 externref)) (memory (export "m") 1 3) (table $t (export "t") 3 9 funcref) (global $g (export "g") (mut i64) (i64.const 5))
     (func $a (export "a") (param i32) (result i32) (block $x (result i32 externref) (try_table (catch $t $x) (throw $t (call $js (local.get 0)) (ref.null extern))) (unreachable)) (drop))
     (func $b (export "b") (param i32) (result i32) (local $s i64) (loop $l (global.set $g (i64.add (global.get $g) (i64.load (local.get 0)))) (i32.store8 offset=7 (local.get 0) (i32.const 300)) (br_if $l (i32.lt_u (local.tee 0 (i32.add (local.get 0) (i32.const 8))) (i32.const 800)))) (memory.grow (i32.const 1)))
     (func (export "c") (param i32) (result i32) (call_indirect (param i32) (result i32) (local.get 0) (i32.rem_u (local.get 0) (i32.const 4))))
     (func (export "d") (param i32) (result i32) (block $x (block $y (block $z (br_table $x $y $z (local.get 0))) (return (i32.const 1))) (return (i32.div_s (i32.const 7) (local.get 0)))) (i32.clz (local.get 0)))
     (elem (i32.const 1) $a $b) (data (i32.const 16) "hello\\00\\01"))`,
]"#;

/// Change bytes of valid modules. A module that is still valid runs: no input may make the engine panic, and each
/// error is an error of JavaScript or a limit.
#[test]
fn random_changes_of_a_module() {
    let mut e = engine();
    e.set_heap_limit(128 << 20);
    run(
        &mut e,
        &format!(
            "var samples = {SAMPLES}.map(wat); var seed = 1; var next = n => {{ seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n }};
             var counts = {{ valid: 0, invalid: 0, trap: 0, done: 0, link: 0 }};
             var values = [0, 1, 2, 3, 100, -1, 2 ** 31, 5n, 1.5, null];
             function step() {{
               let b = samples[next(samples.length)].slice();
               for (let i = next(2); i >= 0; i--) {{
                 const at = 8 + next(b.length - 8);
                 switch (next(5)) {{
                   case 0: b[at] = next(256); break;
                   case 1: b[at] ^= 1 << next(8); break;
                   case 2: b = new Uint8Array([...b.slice(0, at), next(256), ...b.slice(at)]); break;
                   case 3: b = new Uint8Array([...b.slice(0, at), ...b.slice(at + 1 + next(3))]); break;
                   default: b = b.slice(0, at);
                 }}
               }}
               let m;
               try {{ m = new WebAssembly.Module(b); counts.valid++ }} catch (e) {{ if (!(e instanceof WebAssembly.CompileError)) throw e; counts.invalid++; return }}
               const imports = new Proxy({{}}, {{ get: () => new Proxy({{}}, {{ get: () => x => x }}) }});
               let x;
               try {{ x = new WebAssembly.Instance(m, imports).exports }} catch (e) {{ counts.link++; return }}
               for (const f of Object.values(x)) if (typeof f === 'function') for (let i = 0; i < 4; i++) {{
                 try {{ f(values[next(values.length)], values[next(values.length)]); counts.done++ }} catch (e) {{ counts.trap++ }}
               }}
             }}"
        ),
    );
    let rounds = if cfg!(debug_assertions) { 2_000 } else { 40_000 };
    for i in 0..rounds {
        e.set_step_limit(400_000);
        match e.eval_script("step()") {
            Ok(_) | Err(EngineError::StepLimit | EngineError::OutOfMemory) => {}
            Err(error) => panic!("round {i}: {error:?}"),
        }
    }
    e.set_step_limit(0);
    // The test is of value only if all cases occur.
    let counts = run(&mut e, "Object.values(counts).join()");
    assert!(counts.split(',').take(4).all(|n| n.parse::<u32>().unwrap() > rounds / 100), "{counts}");
}
