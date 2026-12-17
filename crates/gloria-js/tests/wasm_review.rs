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
    let rounds = std::env::var("WASM_REVIEW_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(if cfg!(debug_assertions) { 300 } else { 4000 });
    let limit = if rounds > 4000 { 3600 } else { 60 };
    let (mut done, mut size) = (0, 0);
    for seed in 1..=rounds {
        if start.elapsed().as_secs() > limit {
            break;
        }
        let mut g = Gen::new(seed * 0x9e37_79b9_7f4a_7c15);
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
    let cases = include_str!("wasm_review/cases.js").split("\n====\n");
    let want = include_str!("wasm_review/cases.txt").lines();
    for (case, want) in cases.zip(want) {
        let have = match e.eval_script(case) {
            Ok(v) => v,
            Err(EngineError::Thrown { message, .. }) => format!("THROWN {message}"),
            Err(error) => format!("{error:?}"),
        };
        assert_eq!(have, want, "{case}");
    }
}
