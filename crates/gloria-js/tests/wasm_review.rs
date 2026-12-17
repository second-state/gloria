//! The attack tests of an independent review of WebAssembly (docs/js-engine-design.md, section 5c). Each test is a
//! defect that the review found, or a case that a module of a page can make. The input is not trusted: a page gives
//! any bytes and any script.

use gloria_js::{Engine, EngineError};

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
