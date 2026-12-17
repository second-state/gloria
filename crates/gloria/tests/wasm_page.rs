//! WebAssembly in a page (docs/browser-design.md, section 9, "WebAssembly"): the streaming functions, the policies, the
//! structured clone of a module, and the limits. Each `attack` test is one way to get data of another origin, to run
//! code that a policy forbids, or to stop the page. It must fail.

mod common;
mod policies;

use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use policies::*;

/// The reader of the text format: `wat(text)` gives the bytes of a module.
const WAT: &str = include_str!("../../gloria-js/tests/wasm/wat.js");

/// A module with `add`, as bytes.
const ADD: &[u8] = b"\0asm\x01\0\0\0\x01\x07\x01\x60\x02\x7f\x7f\x01\x7f\x03\x02\x01\0\x07\x07\x01\x03add\0\0\x0a\x09\x01\x07\0\x20\0\x20\x01\x6a\x0b";

const TOOLS: &str = "var add = new Uint8Array([0,97,115,109,1,0,0,0,1,7,1,96,2,127,127,1,127,3,2,1,0,7,7,1,3,97,100,100,0,0,10,9,1,7,0,32,0,32,1,106,11]);
    var tell = (p) => p.then((v) => Object.prototype.toString.call(v) + Object.keys(v), (e) => e.name + ': ' + e.message);
    var attempt = (f) => { try { return String(f()); } catch (e) { return e.name + ': ' + e.message; } }; 0";

fn wasm(bytes: &[u8]) -> ScriptedResponse {
    ScriptedResponse::new(200, "application/wasm", bytes)
}

/// A page with a policy and with the tools of the tests.
fn start(policy: &str, body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let mut h = page(policy, body, files);
    h.page.eval(WAT).unwrap();
    h.page.eval(TOOLS).unwrap();
    h
}

/// The value of a promise.
fn wait(h: &mut Harness, promise: &str) -> String {
    h.page.eval(&format!("globalThis.out = 'waits'; ({promise}).then((v) => {{ out = v; }}, (e) => {{ out = e.name + ': ' + e.message; }}); 0")).unwrap_or_else(|e| panic!("{promise}: {e}"));
    settle(h);
    h.page.eval("String(out)").unwrap()
}

// ---- The streaming functions ----

#[test]
fn a_page_compiles_the_response_of_a_request() {
    let mut h = start("", "", &[("http://a.test/add.wasm", wasm(ADD))]);
    assert_eq!(wait(&mut h, "WebAssembly.instantiateStreaming(fetch('/add.wasm')).then((r) => [Object.keys(r), r.instance.exports.add(40, 2)].join())"), "module,instance,42");
    assert_eq!(wait(&mut h, "fetch('/add.wasm').then((r) => WebAssembly.compileStreaming(r)).then((m) => new WebAssembly.Instance(m).exports.add(1, 2))"), "3");
    let names = "return ['compileStreaming', 'instantiateStreaming'].map((n) => { const d = Object.getOwnPropertyDescriptor(WebAssembly, n); return [d.value.name, d.value.length, d.enumerable, d.writable, d.configurable].join(); })";
    assert_eq!(eval(&mut h, names), r#"["compileStreaming,1,true,true,true","instantiateStreaming,1,true,true,true"]"#);
}

#[test]
fn the_source_of_a_stream_must_be_a_good_response() {
    let mut h = start("", "", &[]);
    let no_type = "TypeError: The response does not have the MIME type 'application/wasm'";
    // The results are the results of Chrome, with other messages.
    for (source, expected) in [
        ("new Response(add, W())", "[object WebAssembly.Module]"),
        ("Promise.resolve(new Response(add, W()))", "[object WebAssembly.Module]"),
        ("new Response(add, W(' APPLICATION/wasm\\t'))", "[object WebAssembly.Module]"),
        ("undefined", "TypeError: The source of a WebAssembly module is not a Response"),
        ("add", "TypeError: The source of a WebAssembly module is not a Response"),
        ("{ __proto__: Response.prototype }", "TypeError: The source of a WebAssembly module is not a Response"),
        ("new Response(add)", no_type),
        ("new Response(add, W('application/wasm;'))", no_type),
        ("new Response(add, W('application/wasm; charset=utf-8'))", no_type),
        ("new Response(add, W('application/wasm, application/wasm'))", no_type),
        ("new Response(add, W('text/plain'))", no_type),
        ("new Response(add, { ...W(), status: 404 })", "TypeError: The response has the status 404"),
        ("Response.error()", "TypeError: The response is not readable: its server does not permit it with CORS"),
        ("new Response(null, W())", "CompileError: WebAssembly.compileStreaming(): BufferSource argument is empty"),
        ("new Response(add.slice(0, 9), W())", "CompileError: "),
        ("Promise.reject(new RangeError('q'))", "RangeError: q"),
        ("used()", "TypeError: The body is already used"),
        ("locked()", "TypeError: The stream of the body has a reader"),
    ] {
        eval(&mut h, "globalThis.W = (type = 'application/wasm') => ({ headers: { 'content-type': type } }); globalThis.used = () => { const r = new Response(add, W()); r.text(); return r; }; globalThis.locked = () => { const r = new Response(add, W()); r.body.getReader(); return r; };");
        let out = wait(&mut h, &format!("tell(WebAssembly.compileStreaming({source}))"));
        assert!(out == expected || (expected.ends_with(": ") && out.starts_with(expected)), "{source}: {out}");
    }
    assert_eq!(wait(&mut h, "(() => { const r = new Response(add, W()); return WebAssembly.compileStreaming(r).then(() => r.bodyUsed); })()"), "true");
    assert_eq!(wait(&mut h, "tell(WebAssembly.instantiateStreaming(new Response(add, W()), 5))"), "TypeError: WebAssembly.instantiateStreaming(): Argument 1 must be an object");
}

#[test]
fn attack_a_response_of_another_origin_is_opaque() {
    let url = "http://b.test/secret.wasm";
    let mut h = start("", "", &[(url, wasm(ADD))]);
    let opaque = "TypeError: The response is not readable: its server does not permit it with CORS";
    assert_eq!(wait(&mut h, &format!("tell(WebAssembly.compileStreaming(fetch('{url}', {{ mode: 'no-cors' }})))")), opaque);
    assert_eq!(wait(&mut h, &format!("tell(WebAssembly.instantiateStreaming(fetch('{url}', {{ mode: 'no-cors' }})))")), opaque);
    // The type, the status, and the headers of a response are public members: own properties of the script change nothing.
    let lie = format!("fetch('{url}', {{ mode: 'no-cors' }}).then((r) => tell(WebAssembly.compileStreaming(Object.defineProperties(r, {{ type: {{ value: 'basic' }}, status: {{ value: 200 }}, ok: {{ value: true }}, headers: {{ value: new Headers({{ 'content-type': 'application/wasm' }}) }} }}))))");
    assert_eq!(wait(&mut h, &lie), opaque);
    assert!(wait(&mut h, &format!("tell(WebAssembly.compileStreaming(fetch('{url}')))")).starts_with("TypeError: "));
    h.net.respond("GET", "http://b.test/open.wasm", wasm(ADD).header("Access-Control-Allow-Origin", "*"));
    assert_eq!(wait(&mut h, "tell(WebAssembly.compileStreaming(fetch('http://b.test/open.wasm')))"), "[object WebAssembly.Module]");
}

#[test]
fn attack_the_page_changes_the_built_in_functions() {
    let mut h = start("", "", &[("http://a.test/add.wasm", wasm(ADD))]);
    eval(&mut h, "Promise.resolve = Response.prototype.arrayBuffer = Headers.prototype.get = String.prototype.replace = Array.prototype.filter = () => { throw new Error('the page'); };
        for (const n of ['type', 'status', 'headers']) Object.defineProperty(Response.prototype, n, { get() { throw new Error('the page'); } });");
    assert_eq!(h.page.eval("globalThis.out = 'waits'; (async () => { try { const r = await WebAssembly.instantiateStreaming(fetch('/add.wasm')); out = r.instance.exports.add(2, 3); } catch (e) { out = String(e); } })(); 0").unwrap(), "0");
    settle(&mut h);
    assert_eq!(h.page.eval("String(out)").unwrap(), "5");
}

// ---- The policies ----

#[test]
fn attack_a_policy_forbids_the_compilation() {
    let module = |h: &mut Harness| h.page.eval("attempt(() => new WebAssembly.Module(add))").unwrap();
    for (policy, ok) in [
        ("script-src 'self'", false),
        ("default-src 'self' 'unsafe-inline'", false),
        ("script-src 'wasm-unsafe-eval'", true),
        ("script-src 'WASM-unsafe-eval'", true),
        ("script-src 'unsafe-eval'", true),
        ("default-src 'wasm-unsafe-eval'", true),
        ("default-src 'wasm-unsafe-eval'; script-src 'self'", false),
        ("script-src 'wasm-unsafe-eval', script-src 'self'", false),
        ("img-src 'none'", true),
    ] {
        let mut h = start(&format!("connect-src *; {policy}"), "", &[("http://a.test/add.wasm", wasm(ADD))]);
        console(&mut h);
        let out = module(&mut h);
        if ok {
            assert_eq!(out, "[object WebAssembly.Module]", "{policy}");
            assert_eq!(console(&mut h), Vec::<String>::new());
            continue;
        }
        let directive = policy.rsplit([';', ',']).next().unwrap().trim_ascii();
        let reason = format!("the Content Security Policy directive \"{directive}\" does not permit the compilation");
        assert_eq!(out, format!("CompileError: WebAssembly.Module(): {reason}"), "{policy}");
        assert_eq!(violations(&mut h), [directive], "{policy}");
        for (name, call) in [
            ("compile", "WebAssembly.compile(add)"),
            ("instantiate", "WebAssembly.instantiate(add)"),
            ("compileStreaming", "WebAssembly.compileStreaming(fetch('/add.wasm'))"),
            ("instantiateStreaming", "WebAssembly.instantiateStreaming(fetch('/add.wasm'))"),
        ] {
            assert_eq!(wait(&mut h, &format!("tell({call})")), format!("CompileError: WebAssembly.{name}(): {reason}"), "{policy}");
        }
        // The bytes do not run, so `validate` can read them.
        assert_eq!(h.page.eval("String(WebAssembly.validate(add))").unwrap(), "true");
    }
}

#[test]
fn a_violation_of_webassembly_gives_a_report() {
    let mut h = start("script-src 'self'", "", &[]);
    h.page.eval(WATCH).unwrap();
    eval(&mut h, "return attempt(() => new WebAssembly.Module(add))");
    assert_eq!(eval(&mut h, "return seen"), r#"[["script-src","wasm-eval","enforce","document"]]"#);
    // A policy that only reports does not stop the compilation.
    let report = doc("").header("Content-Security-Policy-Report-Only", "script-src 'self'");
    let mut h = open("http://a.test/", report, &[]);
    h.page.eval(TOOLS).unwrap();
    h.page.eval(WATCH).unwrap();
    assert_eq!(eval(&mut h, "return attempt(() => new WebAssembly.Module(add))"), r#""[object WebAssembly.Module]""#);
    assert_eq!(eval(&mut h, "return seen"), r#"[["script-src","wasm-eval","report","document"]]"#);
}

#[test]
fn attack_a_frame_or_a_worker_compiles_for_the_page() {
    // The policy of the document whose function runs applies. A frame without a response has the policy of its creator.
    let policy = "script-src 'self' 'unsafe-inline' blob:; worker-src blob: 'self'";
    let mut h = start(policy, "<iframe id=f></iframe><iframe id=g srcdoc='<p>x'></iframe>", &[]);
    for frame in ["f", "g"] {
        let out = eval(&mut h, &format!("return attempt(() => new (document.getElementById('{frame}').contentWindow.WebAssembly.Module)(add))"));
        assert!(out.starts_with("\"CompileError: WebAssembly.Module(): the Content Security Policy"), "{frame}: {out}");
    }
    // A worker of a blob: URL has the policy of the page.
    eval(&mut h, "const w = new Worker(URL.createObjectURL(new Blob([`onmessage = (e) => { try { postMessage(String(new WebAssembly.Module(e.data))); } catch (x) { postMessage(x.name + ': ' + x.message); } }`])));
        globalThis.out = 'waits'; w.onmessage = (e) => { out = e.data; }; w.postMessage(add);");
    assert!(h.page.eval("out").unwrap().starts_with("CompileError: WebAssembly.Module(): the Content Security Policy"), "{}", h.page.eval("out").unwrap());
}

// ---- Messages ----

#[test]
fn a_module_goes_to_a_worker_a_port_and_a_channel() {
    let worker = js("onmessage = async (e) => { const m = e.data.m; const i = await WebAssembly.instantiate(m); postMessage([m instanceof WebAssembly.Module, i.exports.add(3, 4), m], []); };
        new BroadcastChannel('c').onmessage = (e) => { postMessage(['channel', new WebAssembly.Instance(e.data).exports.add(5, 5), 0]); };");
    let mut h = start("", "<iframe id=f></iframe>", &[("http://a.test/w.js", worker), ("http://a.test/add.wasm", wasm(ADD))]);
    eval(&mut h, "globalThis.m = new WebAssembly.Module(add); m.own = 1; globalThis.got = []; globalThis.w = new Worker('/w.js');
        w.onmessage = (e) => { const [a, b, m] = e.data; got.push(a, b, m && new WebAssembly.Instance(m).exports.add(1, 1)); }; w.postMessage({ m });");
    assert_eq!(eval(&mut h, "return got"), "[true,7,2]");
    eval(&mut h, "got.length = 0; new BroadcastChannel('c').postMessage(m);");
    assert_eq!(eval(&mut h, "return got"), r#"["channel",10,0]"#);
    // In one heap, a clone shares the code. It is a new object of the realm that gets it.
    assert_eq!(eval(&mut h, "const c = structuredClone(m); return [c !== m, c.own ?? null, new WebAssembly.Instance(c).exports.add(1, 2)]"), "[true,null,3]");
    eval(&mut h, "const { port1, port2 } = new MessageChannel(); got.length = 0; port2.onmessage = (e) => { got.push(e.data instanceof WebAssembly.Module); }; port1.postMessage(m);
        const f = document.getElementById('f').contentWindow; f.onmessage = (e) => { got.push(e.data instanceof f.WebAssembly.Module); }; f.postMessage(m, '*');");
    assert_eq!(eval(&mut h, "return got"), "[true,true]");
    // A policy of the receiver does not stop a module that a script compiled before (WebAssembly Web API).
    let mut h = start("", "", &[("http://a.test/w.js", js("onmessage = (e) => { postMessage(new WebAssembly.Instance(e.data).exports.add(3, 4)); };").header("Content-Security-Policy", "script-src 'self'"))]);
    eval(&mut h, "globalThis.out = 0; const w = new Worker('/w.js'); w.onmessage = (e) => { out = e.data; }; w.postMessage(new WebAssembly.Module(add));");
    assert_eq!(eval(&mut h, "return out"), "7");
}

#[test]
fn attack_a_module_does_not_go_to_another_origin_or_into_a_storage() {
    let frame = "<script>onmessage = (e) => parent.postMessage('message ' + e.data, '*'); onmessageerror = (e) => parent.postMessage('error ' + e.data, '*');</script>";
    let mut h = start("", "<iframe id=f src='http://b.test/f'></iframe>", &[("http://b.test/f", doc(frame))]);
    eval(&mut h, "globalThis.m = new WebAssembly.Module(add); globalThis.got = []; onmessage = (e) => { got.push(e.data); }; document.getElementById('f').contentWindow.postMessage({ m }, '*');");
    assert_eq!(eval(&mut h, "return got"), r#"["error null"]"#);
    for code in ["history.replaceState(m, '')", "history.pushState({ a: [m] }, '')", "structuredClone(m, { transfer: [m] })"] {
        assert!(eval(&mut h, &format!("return attempt(() => {code})")).starts_with("\"DataCloneError: "), "{code}");
    }
    for kind in ["Memory({ initial: 1 })", "Table({ initial: 1, element: 'anyfunc' })", "Global({ value: 'i32' })", "Instance(m)", "Tag({ parameters: [] })"] {
        let code = format!("const x = new WebAssembly.{kind}; return [x, Object.defineProperty(x, Symbol.toStringTag, {{ value: 'Object' }})].map((x) => attempt(() => structuredClone(x)))");
        let error = r#""DataCloneError: Of the objects of WebAssembly, only a Module can be cloned""#;
        // The tag of an instance cannot change: the object is frozen or not, the brand decides.
        assert_eq!(eval(&mut h, &code), format!("[{error},{error}]"), "{kind}");
    }
    h.page.eval("globalThis.out = 'waits'; { const q = indexedDB.open('d'); q.onupgradeneeded = () => q.result.createObjectStore('s'); q.onsuccess = () => { out = attempt(() => q.result.transaction('s', 'readwrite').objectStore('s').put({ m }, 1)); }; } 0").unwrap();
    settle(&mut h);
    assert_eq!(h.page.eval("out").unwrap(), "DataCloneError: A WebAssembly.Module cannot be in a database");
}

#[test]
fn attack_the_buffer_of_a_memory_does_not_move() {
    let mut h = start("", "", &[("http://a.test/w.js", js("onmessage = (e) => { new Uint8Array(e.data)[0] = 9; postMessage(e.data.byteLength); };"))]);
    eval(&mut h, "globalThis.memory = new WebAssembly.Memory({ initial: 1 }); globalThis.b = memory.buffer; globalThis.got = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => { got.push(e.data); };");
    for code in [
        "structuredClone(b, { transfer: [b] })",
        "new MessageChannel().port1.postMessage(b, [b])",
        "w.postMessage(b, [b])",
        "postMessage(b, '*', [b])",
        "{ const other = new ArrayBuffer(4); const v = attempt(() => structuredClone(0, { transfer: [other, b] })); if (other.detached) throw 'moved'; throw new TypeError(v); }",
        "b.transfer()",
    ] {
        assert!(eval(&mut h, &format!("return attempt(() => {code})")).starts_with("\"TypeError: "), "{code}");
    }
    // A byte stream takes the buffer of a view.
    let enqueue = "return attempt(() => new ReadableStream({ type: 'bytes', start(c) { c.enqueue(new Uint8Array(b)); } }))";
    assert!(eval(&mut h, enqueue).starts_with("\"TypeError: "));
    assert!(wait(&mut h, "(async () => { const r = new Response('abc').body.getReader({ mode: 'byob' }); return (await r.read(new Uint8Array(b))).value; })()").starts_with("TypeError"));
    // A message without a transfer has a copy.
    eval(&mut h, "w.postMessage(b);");
    assert_eq!(eval(&mut h, "return [got, b.byteLength, b === memory.buffer, new Uint8Array(b)[0]]"), "[[65536],65536,true,0]");
    // The functions that read or fill bytes work on the memory.
    let read = "const t = new Uint8Array(b, 8, 8); crypto.getRandomValues(t); new TextEncoder().encodeInto('hi', t); return [new TextDecoder().decode(t.subarray(0, 2)), new Blob([t]).size]";
    assert_eq!(eval(&mut h, read), r#"["hi",8]"#);
}

#[test]
fn a_callback_of_the_page_can_grow_the_memory() {
    let mut h = start("", "", &[]);
    let code = "let i; const module = new WebAssembly.Module(wat(`(module (func $f (import \"m\" \"f\")) (memory (export \"memory\") 1) (func (export \"run\") (result i32) (i32.store (i32.const 0) (i32.const 7)) (call $f) (i32.load (i32.const 0))))`));
        i = new WebAssembly.Instance(module, { m: { f() { const old = i.exports.memory.buffer; i.exports.memory.grow(3); if (old.byteLength !== 0) throw 'old'; new Uint8Array(i.exports.memory.buffer)[0]++; document.body.append('x'); } } });
        return [i.exports.run(), i.exports.memory.buffer.byteLength, document.body.textContent]";
    assert_eq!(eval(&mut h, code), r#"[8,262144,"x"]"#);
}

// ---- The limits ----

#[test]
fn attack_a_loop_without_an_end_stops() {
    let module = r#"(module (func (export "run") (loop $l (br $l))))"#;
    let mut h = start("", "", &[("http://a.test/w.js", js(&format!("{WAT}; onmessage = () => {{ new WebAssembly.Instance(new WebAssembly.Module(wat('{module}'))).exports.run(); }};")))]);
    h.page.set_step_budget(2_000_000);
    let error = h.page.eval(&format!("new WebAssembly.Instance(new WebAssembly.Module(wat('{module}'))).exports.run()")).unwrap_err();
    assert!(error.to_string().contains("stopped"), "{error}");
    // The page goes on.
    assert_eq!(eval(&mut h, "return new WebAssembly.Instance(new WebAssembly.Module(add)).exports.add(1, 1)"), "2");
    // A worker gets an error, and it lives.
    h.page.set_worker_budget(100_000, 1_000_000);
    eval(&mut h, "globalThis.errors = []; globalThis.w = new Worker('/w.js'); w.onerror = (e) => { errors.push(e.message); };");
    eval(&mut h, "w.postMessage(1);");
    for _ in 0..50 {
        settle(&mut h);
    }
    assert_eq!(eval(&mut h, "return errors.length"), "1");
}

#[test]
fn attack_deep_recursion_through_the_page() {
    let mut h = start("", "", &[]);
    let code = "let i, depth = 0; i = new WebAssembly.Instance(new WebAssembly.Module(wat(`(module (func $f (import \"m\" \"f\")) (func $g (export \"run\") (call $f)) (func $d (export \"deep\") (call $d)))`)), { m: { f() { depth++; i.exports.run(); } } });
        const names = ['run', 'deep'].map((n) => { try { i.exports[n](); } catch (e) { return e.name; } }); return [names, depth > 20]";
    assert_eq!(eval(&mut h, code), r#"[["RangeError","RangeError"],true]"#);
}

#[test]
fn attack_the_memory_of_a_page_has_a_limit() {
    let small = || {
        let mut h = start("", "", &[]);
        h.page.set_heap_limit(32 << 20);
        h
    };
    for code in [
        "new WebAssembly.Memory({ initial: 8192 })",
        "{ const m = new WebAssembly.Memory({ initial: 1 }); m.grow(8192); }",
        "{ const keep = []; for (;;) keep.push(new WebAssembly.Memory({ initial: 16 })); }",
        "new WebAssembly.Table({ initial: 9000000, element: 'anyfunc' })",
    ] {
        assert!(eval(&mut small(), &format!("return attempt(() => {code})")).starts_with("\"RangeError: "), "{code}");
    }
    let mut h = small();
    assert_eq!(eval(&mut h, "return new WebAssembly.Instance(new WebAssembly.Module(wat(`(module (memory 1) (func (export \"f\") (result i32) (memory.grow (i32.const 8192))))`))).exports.f()"), "-1");
    assert!(h.page.take_events().iter().all(|e| !matches!(e, PageEvent::OutOfMemory { .. })));
}

#[test]
fn attack_a_foreign_frame_has_one_half_of_the_memory() {
    let body = "<script>var keep = [], error = ''; try { for (;;) keep.push(new WebAssembly.Memory({ initial: 16 })); } catch (e) { error = e.name; }</script>";
    let mut h = empty_with_limit(64 << 20, body);
    assert_eq!(eval_frame(&mut h, 0, "return [error, keep.length < 34, keep.length > 8]"), r#"["RangeError",true,true]"#);
    // The page still has room.
    assert_eq!(eval(&mut h, "return new WebAssembly.Memory({ initial: 256 }).buffer.byteLength"), "16777216");
}

/// A page with a heap limit, and a frame of another origin.
fn empty_with_limit(limit: usize, frame: &str) -> Harness {
    let mut h = common::empty();
    h.page.set_heap_limit(limit);
    h.net.respond("GET", "http://a.test/", doc("<iframe src='http://b.test/f'></iframe>"));
    h.net.respond("GET", "http://b.test/f", doc(frame));
    h.page.navigate("http://a.test/");
    settle(&mut h);
    h
}
