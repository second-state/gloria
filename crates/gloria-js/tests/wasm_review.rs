//! The attack tests of an independent review of WebAssembly (docs/js-engine-design.md, section 5c). Each test is a
//! defect that the review found, or a case that a module of a page can make. The input is not trusted: a page gives
//! any bytes and any script.

use gloria_js::{Engine, EngineError};

#[path = "wasm_review/programs.rs"]
mod programs;

/// An engine with `wat`, `instance(text, imports)`, `bytes(list)`, and `error(f)`, which gives the error of a function
/// as text.
fn engine() -> Engine {
    let mut e = Engine::new();
    e.eval_script(include_str!("wasm/wat.js")).expect("wat.js");
    e.eval_script(
        "var instance = (text, imports) => new WebAssembly.Instance(new WebAssembly.Module(wat(text)), imports).exports;
         var module = list => new WebAssembly.Module(new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, ...list]));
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

/// A section of a module: the code and the bytes. The size is a LEB128 number.
fn section(id: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![id];
    leb(body.len() as u64, &mut out);
    out.extend_from_slice(body);
    out
}

fn leb(mut n: u64, out: &mut Vec<u8>) {
    loop {
        let b = (n & 127) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 128);
    }
}

/// The bytes of a list of sections as the text of a JavaScript array.
fn js_list(sections: &[Vec<u8>]) -> String {
    let all: Vec<String> = sections.concat().iter().map(u8::to_string).collect();
    format!("[{}]", all.join(","))
}

/// The export section of a module gives the names in an order that is not the order of the globals. Each mutable
/// global that a script sees has an object, and the instance must give each global its own object. Before the fix,
/// the global 0 used the object of the global 1: a function wrote the bits of an `i64` into a global of the type
/// `externref`, and a script read them as a reference to any object of the heap.
#[test]
fn each_exported_global_has_its_own_object() {
    let mut e = engine();
    let types = section(1, &[1, 0x60, 1, 0x7e, 0]);
    let funcs = section(3, &[1, 0]);
    // The global 0 is a mutable i64 with the value 42, and the global 1 is a mutable externref with null.
    let globals = section(6, &[2, 0x7e, 1, 0x42, 42, 0x0b, 0x6f, 1, 0xd0, 0x6f, 0x0b]);
    // "b" is the global 1, "a" is the global 0, and "set" writes the global 0.
    let exports = section(7, &[3, 1, b'b', 3, 1, 1, b'a', 3, 0, 3, b's', b'e', b't', 0, 0]);
    let code = section(10, &[1, 6, 0, 0x20, 0, 0x24, 0, 0x0b]);
    let list = js_list(&[types, funcs, globals, exports, code]);
    run(&mut e, &format!("var x = new WebAssembly.Instance(module({list})).exports"));
    assert_eq!(run(&mut e, "[typeof x.a.value, x.a.value, x.b.value].join()"), "bigint,42,");
    // The bits of a reference to an object that is not there.
    assert_eq!(run(&mut e, "x.set(-0x3ffffff000001n); x.b.value = {}; [x.a.value, typeof x.b.value].join()"), "-1125899890065409,object");
    e.gc();
    assert_eq!(run(&mut e, "x.a.value = 7n; x.set(x.a.value + 1n); x.a.value"), "8");
}

/// Random functions that are valid and that do not trap: the compiler must give the results of a model. The model has
/// no registers, no lazy operands, and no joined branches. The seed is fixed, and the test has a bound of time.
#[test]
fn the_compiler_gives_the_results_of_a_model() {
    use programs::*;
    let mut e = Engine::new();
    let start = std::time::Instant::now();
    // `WASM_REVIEW_ROUNDS` gives a longer run by hand.
    let rounds: u64 = std::env::var("WASM_REVIEW_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(if cfg!(debug_assertions) { 300 } else { 4000 });
    let limit = if rounds > 4000 { 3600 } else { 60 };
    let (mut done, mut size) = (0, 0);
    for seed in 1..=rounds {
        if start.elapsed().as_secs() > limit {
            break;
        }
        let mut g = Gen::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let n = g.rng.next(5) as u32;
        let stmts = g.stmts(n + 2, 6);
        let result = g.expr(T::I64, 7);
        let bytes = module(&stmts, &result);
        size += bytes.len();
        let list: Vec<String> = bytes.iter().map(u8::to_string).collect();
        let inputs: Vec<(u32, u64)> = (0..3).map(|_| (g.number(T::I32), g.number(T::I64))).map(|(a, b)| match (a, b) {
            (programs::Val::I32(a), programs::Val::I64(b)) => (a, b),
            _ => unreachable!(),
        }).collect();
        e.set_step_limit(50_000_000);
        run(&mut e, &format!("var bytes = new Uint8Array([{}]); var m = new WebAssembly.Module(bytes)", list.join(",")));
        for (p0, p1) in inputs {
            let mut s = State::new(p0, p1);
            let r = match s.run(&stmts).and_then(|_| s.eval(&result)) {
                Ok(v) => match v {
                    programs::Val::I64(x) => x,
                    _ => unreachable!(),
                },
                Err(x) => x,
            };
            let g0 = match s.globals[0] {
                programs::Val::I32(x) => x as u64,
                _ => unreachable!(),
            };
            let g1 = match s.globals[1] {
                programs::Val::I64(x) => x,
                _ => unreachable!(),
            };
            let want = format!("{},{},{},{}", r as i64, s.checksum() as i64, g0, g1 as i64);
            let have = e
                .eval_script(&format!("var t = new WebAssembly.Instance(m).exports; [t.main({}, {}n), t.check(), t.g0(), t.g1.value].join()", p0 as i32, p1 as i64))
                .unwrap_or_else(|error| format!("{error:?}"));
            assert_eq!(have, want, "seed {seed}, inputs {p0} {p1}; bytes: {}", list.join(","));
        }
        done += 1;
    }
    assert!(done >= rounds / 4, "only {done} programs ran");
    eprintln!("{done} programs, {} bytes each on average", size / done as usize);
}

/// The cases of `wasm_review/cases.js`: imports that grow the memory, throw, or call again, getters on the import
/// object, deep recursion, tables and exceptions across instances. `cases.txt` has the results of V8 (Node 24 with
/// `--experimental-wasm-exnref`).
#[test]
fn the_cases_give_the_results_of_v8() {
    let mut e = engine();
    run(&mut e, "var gc = () => {}");
    let cases: Vec<&str> = include_str!("wasm_review/cases.js").split("\n====\n").collect();
    let want: Vec<&str> = include_str!("wasm_review/cases.txt").lines().collect();
    assert_eq!(cases.len(), want.len());
    for (case, want) in cases.into_iter().zip(want) {
        let have = match e.eval_script(case) {
            Ok(v) => v,
            Err(EngineError::Thrown { message, .. }) => format!("THROWN {message}"),
            Err(error) => format!("{error:?}"),
        };
        assert_eq!(have, want, "{case}");
    }
}

/// A handler of WebAssembly does not catch the step limit or the heap limit, and the engine works after them.
#[test]
fn a_handler_does_not_catch_the_limits() {
    let mut e = engine();
    run(&mut e, r#"var x = instance(`(module (memory 1 65536) (table 1 externref)
        (func $spin (loop $l (br $l)))
        (func $eat (loop $l (br_if $l (i32.ne (memory.grow (i32.const 256)) (i32.const -1)))))
        (func $tables (loop $l (br_if $l (i32.ne (table.grow (ref.null extern) (i32.const 1000000)) (i32.const -1)))))
        (func (export "spin") (block $h (try_table (catch_all $h) (call $spin))))
        (func (export "eat") (block $h (try_table (catch_all $h) (call $eat))))
        (func (export "tables") (block $h (try_table (catch_all $h) (call $tables))))
        (func (export "size") (result i32) (memory.size))
        (func (export "length") (result i32) (table.size)))`)"#);
    e.set_step_limit(2_000_000);
    assert!(matches!(e.eval_script("try { x.spin() } catch (e) { 'caught' }"), Err(EngineError::StepLimit)));
    e.set_step_limit(0);
    // Above the limit, a grow fails or ends the run. The memory and the table stay below the limit.
    e.set_heap_limit(64 << 20);
    for (call, size) in [("x.eat()", "x.size() * 65536"), ("x.tables()", "x.length() * 8")] {
        match e.eval_script(&format!("try {{ {call}; 'done' }} catch (e) {{ 'caught ' + e }}")) {
            Ok(v) => assert_eq!(v, "done"),
            Err(error) => assert!(matches!(error, EngineError::OutOfMemory), "{error:?}"),
        }
        let bytes: f64 = run(&mut e, size).parse().unwrap();
        assert!(bytes <= (64 << 20) as f64, "{call}: {bytes} bytes");
    }
    e.set_heap_limit(0);
    assert_eq!(run(&mut e, "x.spin.name"), "3");
}

/// The code of a function needs at most 16 bytes for each byte of its body, and the heap counts it. With a limit,
/// the compilation of a large function ends with `OutOfMemory` before it allocates its code.
#[test]
fn the_code_of_a_large_function_is_in_the_heap_limit() {
    let mut e = engine();
    // A body of 4 MiB with one instruction for each byte: (i32.eqz (i32.eqz ... (local.get 0))).
    let n = 4 << 20;
    run(&mut e, &format!(
        "var size = n => {{ var l = []; do {{ l.push(n >= 128 ? (n & 127) | 128 : n); n = Math.floor(n / 128); }} while (n); return l; }};
         var body = new Uint8Array({n} + 5); body.set([0, 0x20, 0]); body.fill(0x45, 3, {n} + 3); body.set([0x1a, 0x0b], {n} + 3);
         var section = [10, ...size(body.length + size(body.length).length + 1), 1, ...size(body.length)];
         var head = [0, 0x61, 0x73, 0x6d, 1, 0, 0, 0, 1, 5, 1, 0x60, 1, 0x7f, 0, 3, 2, 1, 0, 7, 5, 1, 1, 102, 0, 0];
         var bytes = new Uint8Array(head.length + section.length + body.length);
         bytes.set(head); bytes.set(section, head.length); bytes.set(body, head.length + section.length);
         var big = new WebAssembly.Instance(new WebAssembly.Module(bytes)).exports.f; body = bytes = null"
    ));
    e.gc();
    let before = e.heap_bytes();
    e.set_heap_limit(before + (32 << 20));
    assert!(matches!(e.eval_script("try { big(1) } catch (e) { 'caught' }"), Err(EngineError::OutOfMemory)));
    e.set_heap_limit(0);
    e.gc();
    assert!(e.heap_bytes() < before + (1 << 20), "the code was made: {} bytes", e.heap_bytes() - before);
    run(&mut e, "big(1)");
    let code = e.heap_bytes() - before;
    assert!(code <= 17 * n, "{code} bytes of code for a body of {n} bytes");
}

/// Random calls of exports whose import does a random hostile action: it grows the memory or the table, changes the
/// table and the global, calls an export again, makes a new instance, throws, or collects. The modules have random
/// changes of their bytes too. Nothing may panic, and the engine must stay usable.
#[test]
fn random_hostile_imports() {
    let mut e = engine();
    e.set_heap_limit(256 << 20);
    run(&mut e, r#"
      var seed = 7; var next = n => { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n };
      var text = `(module
        (func $h (import "m" "h") (param i32) (result i32))
        (memory (import "m" "mem") 1 8)
        (table (import "m" "t") 2 funcref)
        (global $g (import "m" "g") (mut i64))
        (tag $e (import "m" "e") (param i32))
        (func $id (export "id") (param i32) (result i32) (local.get 0))
        (func (export "a") (param i32) (result i32)
          (i32.store (i32.and (local.get 0) (i32.const 65535)) (call $h (local.get 0)))
          (i32.add (i32.load (i32.and (local.get 0) (i32.const 65535))) (memory.size)))
        (func (export "b") (param i32) (result i32)
          (global.set $g (i64.add (global.get $g) (i64.const 1)))
          (drop (call $h (i32.const 1)))
          (call_indirect (param i32) (result i32) (local.get 0) (i32.and (local.get 0) (i32.const 3))))
        (func (export "c") (param i32) (result i32)
          (block $k (result i32) (try_table (catch $e $k) (return (call $h (local.get 0)))) (unreachable)))
        (func (export "d") (param i32) (result i32)
          (drop (table.grow (ref.func $id) (i32.const 1))) (drop (memory.grow (i32.const 1))) (return_call $h (local.get 0)))
        (elem (i32.const 0) $id))`;
      var bytes = wat(text);
      var mem, t, g, e, exports = [], depth = 0, counts = { ok: 0, thrown: 0, invalid: 0, link: 0 };
      var hostile = (x) => {
        if (depth > 3) return x;
        depth++;
        try {
          switch (next(10)) {
            case 0: mem.grow(next(2)); break;
            case 1: try { t.grow(1, exports[next(exports.length)]?.id ?? null); } catch (_) {} break;
            case 2: t.set(next(t.length), next(2) ? null : exports[next(exports.length)]?.id ?? null); break;
            case 3: g.value = BigInt(next(1000)); break;
            case 4: { const f = Object.values(exports[next(exports.length)] ?? {}); const h = f[next(f.length)]; if (typeof h === 'function') h(next(70000)); break; }
            case 5: make(); break;
            case 6: throw new WebAssembly.Exception(e, [next(9)]);
            case 7: throw new Error('import');
            case 8: new Uint8Array(mem.buffer).fill(next(256), 0, 64); break;
          }
          return next(100000);
        } finally { depth--; }
      };
      var make = () => {
        let b = bytes;
        if (next(3) === 0) {
          b = bytes.slice();
          const at = 8 + next(b.length - 8);
          b[at] = next(2) ? next(256) : b[at] ^ (1 << next(8));
        }
        let m;
        try { m = new WebAssembly.Module(b); } catch (_) { counts.invalid++; return; }
        try { exports.push(new WebAssembly.Instance(m, { m: { h: hostile, mem, t, g, e } }).exports); } catch (_) { counts.link++; }
        if (exports.length > 8) exports.splice(next(exports.length), 1);
      };
      function step() {
        if (next(50) === 0 || !mem) {
          mem = new WebAssembly.Memory({ initial: 1, maximum: 8 }); t = new WebAssembly.Table({ element: 'anyfunc', initial: 2, maximum: 20 });
          g = new WebAssembly.Global({ value: 'i64', mutable: true }, 0n); e = new WebAssembly.Tag({ parameters: ['i32'] }); exports = [];
        }
        if (exports.length === 0 || next(8) === 0) make();
        const x = exports[next(exports.length)];
        if (!x) return;
        const names = Object.keys(x).filter(n => typeof x[n] === 'function');
        if (names.length === 0) return;
        try { x[names[next(names.length)]](next(70000)); counts.ok++; } catch (_) { counts.thrown++; }
      }"#);
    let start = std::time::Instant::now();
    let rounds: u64 = std::env::var("WASM_REVIEW_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(if cfg!(debug_assertions) { 2_000 } else { 30_000 });
    let limit = if rounds > 30_000 { 3600 } else { 60 };
    for i in 0..rounds {
        if start.elapsed().as_secs() > limit {
            break;
        }
        e.set_step_limit(2_000_000);
        match e.eval_script("step()") {
            Ok(_) | Err(EngineError::StepLimit | EngineError::OutOfMemory) => {}
            Err(error) => panic!("round {i}: {error:?}"),
        }
    }
    e.set_step_limit(0);
    let counts = run(&mut e, "Object.values(counts).join()");
    assert!(counts.split(',').all(|n| n.parse::<u32>().unwrap() > 0), "{counts}");
    eprintln!("ok, thrown, invalid, link: {counts}");
}

