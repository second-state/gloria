//! The attack tests of an independent review of the structured clone of `Blob` and `File` objects
//! (`tests/blob_clone.rs` has the tests of the feature). The page is at `http://a.test`. The other origin is
//! `http://b.test`.

mod common;

use common::{empty, Harness};
use gloria::host::{Clock, ScriptedResponse};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

/// The page and each frame keep the data of each message to the window in `heard`.
const TOOLS: &str = "<script>var heard = []; onmessage = (e) => { heard.push(e.data); };
async function describe(v) { return [Object.prototype.toString.call(v), v.type, v.size, v.name, await v.text()]; }
var tryClone = (v) => { try { structuredClone(v); return 'cloned'; } catch (e) { return e.name; } };</script>";

/// A worker that answers each message with the sizes of its Blob objects, and `messageerror` for a message that
/// it cannot read.
const WORKER: &str = "onmessage = (e) => postMessage(e.data.map ? e.data.map((v) => v.size) : 'other');
onmessageerror = () => postMessage('messageerror');";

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

/// A page at `http://a.test/` with this body. Each origin has a document at `/frame` and at `/other`, and the
/// page has the worker script `/w.js`.
fn page(body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}{body}</body>")));
    for origin in [A, B] {
        for path in ["frame", "other"] {
            h.net.respond("GET", &format!("{origin}/{path}"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}</body>")));
        }
    }
    h.net.respond("GET", &format!("{A}/w.js"), ScriptedResponse::new(200, "text/javascript", WORKER.as_bytes()));
    h.page.navigate(&format!("{A}/"));
    run(&mut h);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    run(h);
    out
}

/// Runs a script of the page, then the page, and gives the JSON text of the global `result`.
fn result(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("globalThis.result = undefined; {{ {code} }} 0")).unwrap_or_else(|e| panic!("{code}: {e}"));
    run(h);
    h.page.eval("JSON.stringify(result)").unwrap()
}

// ---- $.realmBlob: the Blob objects of another realm ----

#[test]
fn an_object_of_a_frame_that_only_looks_like_a_blob_is_not_a_blob() {
    let mut h = page(&format!("<iframe src='{A}/frame'></iframe>"));
    h.page.eval_in_frame(0, "window.mine = new File(['zz'], 'z.txt', { lastModified: 7 }); 0").unwrap();
    let out = result(
        &mut h,
        "const w = frames[0];
         const fake = [w.Blob.prototype, w.File.prototype, w.Object.create(w.File.prototype), new w.Proxy(w.mine, {}), new Proxy(w.mine, {}),
                       w.eval('({ [Symbol.toStringTag]: \"Blob\", size: 2 })'), w.eval('new Proxy({}, { getPrototypeOf() { return File.prototype; } })')];
         // The last object is a plain object of the frame for the clone: it gives an empty object.
         result = fake.map(tryClone);
         // A subclass of the Blob class of the frame, and a Blob of the frame with own members, clone with the
         // state of the Blob.
         const sub = w.eval('new (class extends Blob { get size() { return 99; } })([\"sub\"], { type: \"a/b\" })');
         Object.defineProperty(w.mine, 'name', { value: 'not this' });
         const copies = structuredClone([sub, w.mine]);
         Promise.all(copies.map(describe)).then((d) => { result.push(d, copies[1] instanceof File); })",
    );
    assert_eq!(
        out,
        r#"["DataCloneError","DataCloneError","DataCloneError","DataCloneError","DataCloneError","DataCloneError","cloned",[["[object Blob]","a/b",3,null,"sub"],["[object File]","",2,"z.txt","zz"]],true]"#
    );
}

/// A Blob object of a document that the frame does not show now: the document navigated to another origin, to
/// the same origin, or the page removed the frame. The realm of the old document has no state of a page, so
/// `$.realmBlob` gives nothing, and the clone throws. The page does not stop, and a copy that the page made
/// before keeps its bytes.
#[test]
fn a_blob_of_a_document_that_went_away_does_not_clone() {
    for (to, remove) in [(format!("{B}/other"), false), (format!("{A}/other"), false), (String::new(), true)] {
        let mut h = page(&format!("<iframe id=f src='{A}/frame'></iframe>"));
        h.page.eval_in_frame(0, "window.mine = new File(['the bytes'], 'm.txt', { type: 'x/y' }); 0").unwrap();
        eval(&mut h, "globalThis.kept = frames[0].mine; globalThis.early = structuredClone(kept); 0");
        assert_eq!(eval(&mut h, "tryClone(kept)"), "cloned");
        if remove {
            eval(&mut h, "document.getElementById('f').remove(); 0");
        } else {
            eval(&mut h, &format!("document.getElementById('f').src = '{to}'; 0"));
        }
        h.page.gc();
        assert_eq!(eval(&mut h, "tryClone(kept)"), "DataCloneError", "{to} {remove}");
        assert_eq!(eval(&mut h, "tryClone({ list: [1, kept] })"), "DataCloneError", "{to} {remove}");
        let out = result(&mut h, "describe(early).then((d) => { result = [d, early instanceof File]; })");
        assert_eq!(out, r#"[["[object File]","x/y",9,"m.txt","the bytes"],true]"#, "{to} {remove}");
    }
}

/// A sandboxed frame has an opaque origin: the page cannot reach its objects, and a Blob of the frame comes to
/// the page as text.
#[test]
fn a_blob_of_a_sandboxed_frame_comes_as_a_copy() {
    let mut h = page(&format!("<iframe sandbox='allow-scripts' src='{A}/frame'></iframe>"));
    h.page.eval_in_frame(0, "window.mine = new Blob(['sandboxed'], { type: 'q/r' }); parent.postMessage({ b: mine }, '*'); 0").unwrap();
    run(&mut h);
    let out = result(
        &mut h,
        "let reach; try { reach = String(frames[0].mine); } catch (e) { reach = e.name; }
         describe(heard[0].b).then((d) => { result = [reach, d, heard[0].b instanceof Blob]; })",
    );
    assert_eq!(out, r#"["SecurityError",["[object Blob]","q/r",9,null,"sandboxed"],true]"#);
}

// ---- The budgets ----

/// A copy of a Blob in one heap uses the bytes of the original, so a script can make many Blob objects with the
/// same bytes for nothing. A message that has them must not make Rust copy the bytes one time for each object:
/// the page refuses a message that no queue takes before it copies a byte.
#[test]
fn many_copies_of_one_blob_in_a_message_do_not_go() {
    let mut h = page("");
    eval(
        &mut h,
        "globalThis.big = new Blob([new Uint8Array(1 << 20)]); globalThis.copies = Array.from({ length: 100 }, () => structuredClone(big));
         globalThis.w = new Worker('/w.js'); globalThis.answers = []; w.onmessage = (e) => answers.push(e.data); 0",
    );
    // The copies hold the bytes of `big` one time.
    assert_eq!(h.page.blob_memory(), 1 << 20);
    let out = result(
        &mut h,
        "const send = (f) => { try { f(); return 'sent'; } catch (e) { return e.name; } };
         const c = new BroadcastChannel('big'), listener = new BroadcastChannel('big');
         result = [send(() => w.postMessage(copies)), send(() => c.postMessage(copies))];
         c.close(); listener.close();
         // The messages that wait in a port go with the port when it goes to another heap: 4 messages of 30 MiB
         // each are more than one queue takes.
         const m = new MessageChannel();
         for (let i = 0; i < 4; i++) m.port1.postMessage(copies.slice(i * 25, i * 25 + 30));
         result.push(send(() => w.postMessage(null, [m.port2])));
         // A message that fits goes.
         result.push(send(() => w.postMessage(copies.slice(0, 3))));",
    );
    assert_eq!(out, r#"["QuotaExceededError","QuotaExceededError","QuotaExceededError","sent"]"#);
    assert_eq!(eval(&mut h, "JSON.stringify(answers)"), "[[1048576,1048576,1048576]]");
    assert_eq!(h.page.message_memory(), 0);
}

/// The copy in one heap shares the part of the budget of the original. The part goes back only when the last
/// copy goes away, and the end of the URL of the original does not change the copy.
#[test]
fn a_copy_keeps_its_bytes_after_the_original_and_its_url_go_away() {
    let mut h = page("");
    let start = h.page.blob_memory();
    eval(&mut h, "globalThis.orig = new Blob(['shared bytes']); globalThis.url = URL.createObjectURL(orig); 0");
    let with_url = h.page.blob_memory();
    eval(&mut h, "globalThis.copy = structuredClone(orig); 0");
    assert_eq!(h.page.blob_memory(), with_url, "the copy has no bytes of its own");
    eval(&mut h, "URL.revokeObjectURL(url); orig = null; 0");
    h.page.gc();
    assert_eq!(h.page.blob_memory(), start + 12);
    let out = result(&mut h, "copy.text().then((t) => { result = [t, structuredClone(copy).size]; })");
    assert_eq!(out, r#"["shared bytes",12]"#);
    eval(&mut h, "copy = null; 0");
    h.page.gc();
    assert_eq!(h.page.blob_memory(), start);
}

/// A Blob of a frame of the same origin that the page cloned keeps its bytes when the frame navigates.
#[test]
fn a_copy_of_a_blob_of_a_frame_lives_after_the_frame_navigated() {
    let mut h = page(&format!("<iframe id=f src='{A}/frame'></iframe>"));
    h.page.eval_in_frame(0, "window.mine = new Blob(['of the frame']); 0").unwrap();
    eval(&mut h, &format!("globalThis.copy = structuredClone(frames[0].mine); document.getElementById('f').src = '{B}/other'; 0"));
    for _ in 0..2 {
        h.page.gc();
    }
    let out = result(&mut h, "copy.text().then((t) => { result = t; })");
    assert_eq!(out, r#""of the frame""#);
    assert_eq!(h.page.blob_memory(), 12);
}

/// One File object can be the value of many entries of a FormData. The multipart body of the entries goes into the
/// heap, so the page checks the room of the heap before it copies each entry: a script cannot make Rust hold the
/// bytes of the File one time for each entry.
#[test]
fn a_form_data_with_one_file_many_times_does_not_fill_the_memory() {
    let mut h = page("");
    h.page.set_heap_limit(64 << 20);
    let out = result(
        &mut h,
        "const f = new File([new Uint8Array(1 << 20)], 'f'); const fd = new FormData();
         for (let i = 0; i < 200; i++) fd.append('a', f);
         try { new Response(fd); result = 'made'; } catch (e) { result = e.name; }
         // A FormData that fits gives its body.
         const small = new FormData(); small.append('a', f); small.append('b', f);
         new Response(small).arrayBuffer().then((b) => { result = [result, b.byteLength > 2 << 20]; })",
    );
    assert_eq!(out, r#"["RangeError",true]"#);
}

/// The state of a history entry and a message to a window of another origin hold the bytes of a Blob as base64
/// text. The text of a Blob of 1 MiB took more than 64 MiB of heap: a string with one character for each byte
/// grew by `+=`, and the decode made a string for each byte. The task then stopped with no `catch`.
#[test]
fn the_text_of_a_blob_needs_little_heap() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    h.page.set_heap_limit(64 << 20);
    let out = result(
        &mut h,
        "const big = new Blob([new Uint8Array(1 << 20).fill(7)], { type: 'a/b' });
         history.pushState({ big, buffer: new Uint8Array(1 << 20).fill(8).buffer }, '');
         const s = history.state;
         frames[0].postMessage(big, '*');
         s.big.bytes().then((b) => { result = [s.big.size, s.big.type, b[0], b[b.length - 1], s.buffer.byteLength, new Uint8Array(s.buffer)[5]]; })",
    );
    assert_eq!(out, "[1048576,\"a/b\",7,7,1048576,8]");
    let out = h.page.eval_in_frame(0, "heard.length + ' ' + heard[0].size").unwrap();
    assert_eq!(out, "1 1048576");
    assert!(h.page.heap_memory().peak <= 64 << 20);
}

/// `$.realmBlob` gives the parts of a Blob of a frame as an array of the realm of the frame. The bindings of the
/// page must not call the iterator of that array: a script of the frame can change it. (The guard of the
/// built-in objects also covers the objects of another realm; this test keeps it so.)
#[test]
fn the_clone_of_a_blob_of_a_frame_calls_no_function_of_the_frame() {
    let mut h = page(&format!("<iframe src='{A}/frame'></iframe>"));
    h.page
        .eval_in_frame(
            0,
            "window.mine = new File(['zz'], 'z.txt'); window.hits = 0;
             const it = [][Symbol.iterator], proto = Object.getPrototypeOf(it.call([])), next = proto.next;
             Array.prototype[Symbol.iterator] = function () { hits++; return it.call(this); };
             proto.next = function () { hits++; return next.call(this); };
             0",
        )
        .unwrap();
    // The last destructuring is of a script of the page: it calls the iterator of the frame.
    let out = result(
        &mut h,
        "const c = structuredClone(frames[0].mine); const during = frames[0].hits; const [one] = frames[0].eval('[1]');
         c.text().then((t) => { result = [t, c.name, during, frames[0].hits > 0, one]; })",
    );
    assert_eq!(out, r#"["zz","z.txt",0,true,1]"#);
}
