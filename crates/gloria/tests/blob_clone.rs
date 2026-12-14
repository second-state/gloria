//! The structured clone of `Blob` and `File` objects (HTML Standard, section 2.7; File API, section 4.3):
//! `structuredClone`, `postMessage` to a worker, to a port, and to a frame of the same origin and of another
//! origin, `BroadcastChannel`, and the state of a history entry. The attack tests: an object that only looks like a
//! Blob, and a Blob that does not fit in the budget of the messages or of the Blob objects.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;

use common::{empty, Harness};
use gloria::host::{Clock, ScriptedResponse};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

/// The page and each frame keep the data of each message to the window in `heard`.
const TOOLS: &str = "<script>var heard = []; onmessage = (e) => { heard.push(e.data); };
async function describe(v) { return [Object.prototype.toString.call(v), v instanceof File, v.type, v.size, v.name, v.lastModified, await v.text()]; }</script>";

/// A worker that describes each Blob of a message and sends the message back. A message that it cannot read
/// gives the answer `messageerror`.
const WORKER: &str = "onmessage = async (e) => { const out = []; for (const v of e.data.list) out.push([v instanceof Blob, v instanceof File, v.type, v.size, v.name, v.lastModified, await v.text()]); postMessage({ out, back: e.data.list }); };
onmessageerror = () => postMessage('messageerror');";

fn script(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/javascript", body.as_bytes())
}

/// Pumps the page until no request is open, no task waits, and the display list is current.
fn run(h: &mut Harness) {
    for _ in 0..30 {
        h.clock.advance(20.0);
        let pump = h.page.pump();
        let due = pump.next_timer.is_some_and(|t| t <= h.clock.now());
        if !pump.loading && !pump.needs_paint && !due {
            return;
        }
    }
}

/// A page at `http://a.test/` with this body. Each origin has an empty document at `/frame`, and the page has the
/// worker script `/w.js`.
fn page(body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}{body}</body>")));
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/frame"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}</body>")));
    }
    h.net.respond("GET", &format!("{A}/w.js"), script(WORKER));
    h.page.navigate(&format!("{A}/"));
    run(&mut h);
    h
}

/// Runs a script of the page, then the page, and gives the JSON text of the global `result`.
fn result(h: &mut Harness, code: &str) -> String {
    // The block keeps the names of the code out of the global scope.
    h.page.eval(&format!("globalThis.result = undefined; {{ {code} }} 0")).unwrap_or_else(|e| panic!("{code}: {e}"));
    run(h);
    h.page.eval("JSON.stringify(result)").unwrap()
}

fn result_in_frame(h: &mut Harness, code: &str) -> String {
    h.page.eval_in_frame(0, &format!("globalThis.result = undefined; {{ {code} }} 0")).unwrap_or_else(|e| panic!("{code}: {e}"));
    run(h);
    h.page.eval_in_frame(0, "JSON.stringify(result)").unwrap()
}

const MADE: &str = "globalThis.b = new Blob(['hello'], { type: 'Text/Plain' }); globalThis.f = new File([new Uint8Array([104, 105])], 'a.bin', { type: 'x/y', lastModified: 42 })";
const DESCRIBED: &str = r#"["[object Blob]",false,"text/plain",5,null,null,"hello"],["[object File]",true,"x/y",2,"a.bin",42,"hi"]"#;

#[test]
fn structured_clone_copies_a_blob_and_a_file_without_a_copy_of_the_bytes() {
    let mut h = page("");
    h.page.eval(&format!("{MADE}; 0")).unwrap();
    let held = h.page.blob_memory();
    assert_eq!(held, 7);
    let out = result(
        &mut h,
        "const c = structuredClone({ b, f, again: b });
         Promise.all([describe(c.b), describe(c.f)]).then((d) => { globalThis.s = c.b.slice(1, 3); result = [d, c.again === c.b, c.b !== b, c.f !== f, s.size]; })",
    );
    assert_eq!(out, format!("[[{DESCRIBED}],true,true,true,2]"));
    // A Blob does not change: the copy uses the bytes of the original, and the budget has them one time.
    // The global `s` keeps the slice, so that a collection does not free its 2 bytes before the check.
    assert_eq!(h.page.blob_memory(), held + 2);
    h.page.eval("globalThis.copy = structuredClone([b, f]); b = f = s = null; 0").unwrap();
    run(&mut h);
    h.page.gc();
    assert_eq!(h.page.blob_memory(), 7, "the copies keep the bytes");
    assert_eq!(result(&mut h, "Promise.all(copy.map(describe)).then((d) => { result = d; })"), format!("[{DESCRIBED}]"));
    h.page.eval("copy = null; 0").unwrap();
    run(&mut h);
    h.page.gc();
    assert_eq!(h.page.blob_memory(), 0);
}

#[test]
fn an_object_that_looks_like_a_blob_is_not_a_blob() {
    let mut h = page("");
    let out = result(
        &mut h,
        "const fake = [{ __proto__: Blob.prototype }, Object.create(File.prototype), { [Symbol.toStringTag]: 'Blob', size: 3, type: 'x', name: 'n' },
                       new Proxy(new Blob(['p']), {}), { [Symbol.toStringTag]: 'File' }];
         result = fake.map((v) => { try { structuredClone(v); return 'cloned'; } catch (e) { return e.name; } });
         // A true Blob with own members, and a subclass, clone with the state of the Blob.
         const real = new Blob(['real'], { type: 'a/b' });
         Object.defineProperty(real, 'type', { get() { throw new Error('the clone read a member'); } });
         Object.defineProperty(real, Symbol.toStringTag, { value: 'Object' });
         Object.defineProperty(real, 'size', { value: 99 });
         const sub = new (class extends File { get name() { return 'not this'; } })(['s'], 'sub.txt', { lastModified: 3 });
         const copies = structuredClone([real, sub]);
         Promise.all(copies.map(describe)).then((d) => { result.push(d, Object.getPrototypeOf(copies[1]) === File.prototype); })",
    );
    assert_eq!(
        out,
        r#"["DataCloneError","DataCloneError","DataCloneError","DataCloneError","DataCloneError",[["[object Blob]",false,"a/b",4,null,null,"real"],["[object File]",true,"",1,"sub.txt",3,"s"]],true]"#
    );
}

#[test]
fn a_blob_goes_to_a_worker_and_back() {
    let mut h = page("");
    let out = result(
        &mut h,
        &format!(
            "{MADE}; const w = new Worker('/w.js');
             w.onmessage = (e) => {{ Promise.all(e.data.back.map(describe)).then((d) => {{ result = [e.data.out, d, e.data.back[0] !== b]; }}); }};
             w.postMessage({{ list: [b, f] }})"
        ),
    );
    assert_eq!(
        out,
        format!(r#"[[[true,false,"text/plain",5,null,null,"hello"],[true,true,"x/y",2,"a.bin",42,"hi"]],[{DESCRIBED}],true]"#)
    );
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn a_blob_goes_through_ports_channels_and_the_history() {
    let mut h = page("");
    h.page.eval(&format!("{MADE}; 0")).unwrap();
    let out = result(
        &mut h,
        "const c = new MessageChannel(); const got = [];
         const one = new BroadcastChannel('blobs'), two = new BroadcastChannel('blobs');
         history.pushState({ list: [b, f] }, '');
         const state = history.state;
         const done = async () => {
           if (got.length < 2) return;
           result = [await Promise.all(got[0].map(describe)), await Promise.all(got[1].list.map(describe)), await Promise.all(state.list.map(describe)), state === history.state];
           one.close(); two.close();
         };
         c.port1.onmessage = (e) => { got.unshift(e.data); done(); };
         two.onmessage = (e) => { got.push(e.data); done(); };
         c.port2.postMessage([b, f]);
         one.postMessage({ list: [b, f] })",
    );
    assert_eq!(out, format!("[[{DESCRIBED}],[{DESCRIBED}],[{DESCRIBED}],true]"));
}

#[test]
fn a_blob_goes_to_a_frame_of_the_same_origin_and_back() {
    let mut h = page(&format!("<iframe src='{A}/frame'></iframe>"));
    // The page gives its objects to the window of the frame: the frame has its own `Blob` class.
    h.page.eval(&format!("{MADE}; frames[0].postMessage([b, f], '*'); 0")).unwrap();
    run(&mut h);
    let out = result_in_frame(&mut h, "Promise.all(heard[0].map(describe)).then((d) => { result = [d, heard[0][0] instanceof Blob, heard[0][1] instanceof File]; })");
    assert_eq!(out, format!("[[{DESCRIBED}],true,true]"));
    // The frame sends a Blob of its realm, and the page clones a Blob of the frame.
    h.page.eval_in_frame(0, "window.mine = new File(['zz'], 'z.txt', { lastModified: 7 }); parent.postMessage(mine, '*'); 0").unwrap();
    run(&mut h);
    let out = result(
        &mut h,
        "const copy = structuredClone(frames[0].mine);
         Promise.all([describe(heard[0]), describe(copy)]).then((d) => { result = [d, heard[0] instanceof File, copy instanceof File, copy !== frames[0].mine]; })",
    );
    assert_eq!(out, r#"[[["[object File]",true,"",2,"z.txt",7,"zz"],["[object File]",true,"",2,"z.txt",7,"zz"]],true,true,true]"#);
}

#[test]
fn a_blob_goes_to_a_frame_of_another_origin_as_text() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    h.page.eval(&format!("{MADE}; frames[0].postMessage({{ list: [b, f] }}, '*'); 0")).unwrap();
    run(&mut h);
    let out = result_in_frame(&mut h, "Promise.all(heard[0].list.map(describe)).then((d) => { result = d; })");
    assert_eq!(out, format!("[{DESCRIBED}]"));
}

// ---- The budgets ----

#[test]
fn a_blob_larger_than_the_budget_of_the_messages_does_not_go() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    h.page.set_message_limit(10_000);
    h.page.eval("globalThis.big = new Blob([new Uint8Array(20000)]); globalThis.w = new Worker('/w.js'); globalThis.answers = []; w.onmessage = (e) => answers.push(e.data); 0").unwrap();
    run(&mut h);
    let out = result(
        &mut h,
        "const c = new BroadcastChannel('big'), listener = new BroadcastChannel('big');
         result = [() => w.postMessage({ list: [big] }), () => c.postMessage(big)].map((f) => { try { f(); return 'sent'; } catch (e) { return e.name; } });
         // The names of the open channels are in the budget of the messages.
         c.close(); listener.close()",
    );
    assert_eq!(out, r#"["QuotaExceededError","QuotaExceededError"]"#);
    assert_eq!(h.page.message_memory(), 0);
    // A message to a window of another origin does not go, and the console log gets a line.
    h.page.take_log();
    run(&mut h);
    assert_eq!(h.page.message_memory(), 0);
    h.page.eval("frames[0].postMessage(big, '*'); 0").unwrap();
    assert_eq!(h.page.message_memory(), 0);
    assert_eq!(h.page.take_log().iter().filter(|l| l.text.contains("dropped a message")).count(), 1);
    run(&mut h);
    assert_eq!(h.page.eval_in_frame(0, "String(heard.length)").unwrap(), "0");
    assert_eq!(h.page.eval("JSON.stringify(answers)").unwrap(), "[]");
    assert_eq!(h.page.blob_memory(), 20000, "only the Blob of the page holds bytes");
    // A Blob that fits goes.
    let out = result(&mut h, "w.onmessage = (e) => { result = e.data.out[0].slice(0, 4); }; w.postMessage({ list: [new Blob(['x'.repeat(2000)])] })");
    assert_eq!(out, "[true,false,\"\",2000]");
}

#[test]
fn a_receiver_without_room_for_the_bytes_gets_a_messageerror() {
    let mut h = page("");
    h.page.set_blob_limit(30_000);
    h.page.eval("globalThis.big = new Blob([new Uint8Array(20000)]); 0").unwrap();
    // A clone in one heap uses the bytes of the original: it fits.
    assert_eq!(h.page.eval("String(structuredClone(big).size)").unwrap(), "20000");
    assert_eq!(h.page.blob_memory(), 20000);
    // A worker needs its own copy of the bytes, and the page has no room for it.
    let out = result(&mut h, "const w = new Worker('/w.js'); w.onmessage = (e) => { result = e.data; }; w.postMessage({ list: [big] })");
    assert_eq!(out, r#""messageerror""#);
    h.page.gc();
    assert_eq!(h.page.blob_memory(), 20000);
    assert_eq!(h.page.message_memory(), 0);
}

