//! Workers: the attack tests. A worker has an engine and a heap of its own, and it has the origin of the document
//! that made it. Each test is one way to get an object of another heap, or data of another origin, through a
//! worker. It must fail.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use workers::{errors, json, run, script, script_errors, EVAL};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn tick(h: &mut Harness) {
    for _ in 0..3 {
        h.clock.advance(20.0);
        run(h);
    }
}

/// A page at `http://a.test/` with a secret, a cookie, and a frame of `http://b.test/frame` with `frame_body`.
/// The two origins have the worker script `/eval.js` (`workers::EVAL`).
fn pair(frame_body: &str, sandbox: Option<&str>) -> Harness {
    let mut h = empty();
    let attr = sandbox.map(|s| format!(" sandbox='{s}'")).unwrap_or_default();
    let tools = "<script>var answer; function ask(w, code) { answer = 'no answer'; w.onmessage = (e) => { answer = e.data; }; w.postMessage(code); }
                 function attempt(f) { try { const v = f(); return typeof v === 'object' ? 'object' : String(v); } catch (e) { return 'throws ' + e.name; } }</script>";
    h.net.respond(
        "GET",
        &format!("{A}/"),
        ScriptedResponse::html(&format!(
            "<!doctype html><body>{tools}<script>var secret = 'the secret of a'; document.cookie = 'sid=a-cookie'; var seen = []; onerror = (m) => {{ seen.push(m); }};
             var blobOfA = URL.createObjectURL(new Blob(['postMessage(1)'], {{ type: 'text/javascript' }}));</script><iframe id=f{attr} src='{B}/frame'></iframe>"
        )),
    );
    h.net.respond("GET", &format!("{B}/frame"), ScriptedResponse::html(&format!("<!doctype html><body>{tools}<script>var secret = 'the secret of b';</script>{frame_body}")));
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/eval.js"), script(EVAL));
        h.net.respond("GET", &format!("{origin}/private"), ScriptedResponse::new(200, "text/plain", format!("private data of {origin}").as_bytes()));
    }
    h.page.navigate(&format!("{A}/"));
    tick(&mut h);
    h
}

fn top(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    tick(h);
    out
}

fn frame(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval_in_frame(0, code).unwrap_or_else(|e| panic!("{code}: {e}"));
    tick(h);
    out
}

/// Evaluates code in the worker `w` of the page, or of the frame.
fn ask_top(h: &mut Harness, code: &str) -> String {
    top(h, &format!("ask(w, {}); 0", workers::quote(code)));
    json(h, "answer")
}

fn ask_frame(h: &mut Harness, code: &str) -> String {
    frame(h, &format!("ask(w, {}); 0", workers::quote(code)));
    h.page.eval_in_frame(0, "JSON.stringify(answer)").unwrap()
}

#[test]
fn a_message_is_a_copy_and_no_object_goes_to_the_other_heap() {
    let mut h = pair("", None);
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    // The worker changes the built-in objects of its heap. The heap of the page does not change.
    assert_eq!(ask_top(&mut h, "(Object.prototype.polluted = 'yes', Array.prototype.extra = () => 'added', Math.max = null, globalThis.undefinedButSet = 1, ({}).polluted)"), r#""yes""#);
    assert_eq!(top(&mut h, "[typeof ({}).polluted, typeof [].extra, typeof Math.max, typeof undefinedButSet].join()"), "undefined,undefined,function,undefined");
    // The other direction.
    top(&mut h, "Object.prototype.fromPage = 'page'; 0");
    assert_eq!(ask_top(&mut h, "typeof ({}).fromPage"), r#""undefined""#);
    // The objects of a message are objects of the heap of the receiver.
    top(&mut h, "var sent = { list: [1, 2], when: new Date(0), e: new RangeError('r') }; var got; w.onmessage = (e) => { got = e; }; w.postMessage('(onmessage = (e) => { self.last = e.data; postMessage(e.data); }, 0)'); 0");
    top(&mut h, "w.postMessage(sent); 0");
    assert_eq!(
        top(&mut h, "[got.data !== sent, got.data.list !== sent.list, Object.getPrototypeOf(got.data) === Object.prototype, got.data.list instanceof Array, got.data.when instanceof Date, got.data.e instanceof RangeError, got.data.e.constructor === RangeError].join()"),
        "true,true,true,true,true,true,true"
    );
    // A change of the copy in the page does not change the value of the worker.
    top(&mut h, "got.data.list.push(3); sent.list.push(4); w.onmessage = (e) => { got = e.data; }; w.postMessage('x'); 0");
    assert_eq!(json(&mut h, "got"), r#""x""#);
}

#[test]
fn a_buffer_that_was_not_transferred_is_not_shared() {
    let mut h = pair("", None);
    top(&mut h, "var w = new Worker('/eval.js'); var bytes = new Uint8Array([1, 2, 3]); var back; w.onmessage = (e) => { back = e.data; };
                 w.postMessage('(onmessage = (e) => { if (e.data === 0) return postMessage([kept.byteLength, kept.detached]); new Uint8Array(e.data.buffer || e.data)[0] = 99; self.kept = e.data; postMessage(e.data, e.data.buffer ? [] : [e.data]); }, 0)'); 0");
    top(&mut h, "w.postMessage(bytes); 0");
    assert_eq!(top(&mut h, "[bytes[0], back[0], back.buffer !== bytes.buffer].join()"), "1,99,true");
    // After a transfer to the worker and back, the page has the bytes, and the worker has none: no heap sees the
    // changes of the other.
    top(&mut h, "var moved = new Uint8Array([5, 6]).buffer; w.postMessage(moved, [moved]); 0");
    assert_eq!(top(&mut h, "[moved.byteLength, back.byteLength, new Uint8Array(back)[0]].join()"), "0,2,99");
    top(&mut h, "new Uint8Array(back)[1] = 77; var n; w.onmessage = (e) => { n = e.data; }; w.postMessage(0); 0");
    assert_eq!(json(&mut h, "n"), "[0,true]");
}

#[test]
fn a_blob_of_a_message_is_a_copy_and_a_forged_blob_does_not_go() {
    let mut h = pair("", None);
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    // An object with the members and the prototype of a Blob is not a Blob: the worker cannot make the page read
    // bytes that the object does not have.
    let forged = "[{ __proto__: Blob.prototype, size: 3, type: 'x' }, Object.create(File.prototype), { [Symbol.toStringTag]: 'File', name: 'n', size: 1 }]
                  .map((v) => { try { postMessage(v); return 'sent'; } catch (e) { return e.name; } })";
    assert_eq!(ask_top(&mut h, forged), r#"["DataCloneError","DataCloneError","DataCloneError"]"#);
    // The worker gets its own Blob: a URL of it has the origin of the worker, and the page keeps its Blob.
    top(&mut h, "var mine = new Blob(['of the page'], { type: 'text/plain' }); w.postMessage('(onmessage = async (e) => { postMessage([e.data instanceof Blob, URL.createObjectURL(e.data).startsWith(\"blob:http://a.test/\"), await e.data.text()]); }, 0)'); 0");
    top(&mut h, "w.postMessage(mine); 0");
    assert_eq!(json(&mut h, "answer"), r#"[true,true,"of the page"]"#);
}

#[test]
fn a_worker_cannot_reach_the_internal_functions_or_the_page() {
    let mut h = pair("", None);
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    assert_eq!(
        ask_top(
            &mut h,
            "[Object.getOwnPropertyNames(self).filter((k) => /^(\\$|hooks|internal|GloriaBindings|worker[A-Z]|net[A-Z]|document|window|parent|top|opener|frames|localStorage|sessionStorage|cookie)/.test(k)),
              typeof secret, typeof seen, typeof blobOfA, typeof ask,
              (() => { try { return Function('return this')() === self; } catch (e) { return e.name; } })(),
              (() => { const names = []; for (let o = self; o; o = Object.getPrototypeOf(o)) names.push(o.constructor && o.constructor.name); return names.join('>'); })(),
              (() => { try { return typeof postMessage.constructor('return typeof document')(); } catch (e) { return e.name; } })(),
              (() => { try { return String(new Error('x').stack).includes('a.test/eval.js'); } catch (e) { return e.name; } })()]"
        ),
        r#"[[],"undefined","undefined","undefined","undefined",true,"DedicatedWorkerGlobalScope>DedicatedWorkerGlobalScope>WorkerGlobalScope>EventTarget>Object","string",true]"#
    );
    // The events of the worker have no object of the page, and the event of an error in the owner has no object
    // of the worker.
    assert_eq!(ask_top(&mut h, "new Promise((r) => { onmessage = (e) => r([e.source, e.ports.length, e.origin, e.target === self, e.currentTarget === self, e.srcElement === self]); })"), r#""no answer""#);
    assert_eq!(ask_top(&mut h, "1"), r#"[null,0,"",true,true,true]"#);
    top(&mut h, "var err; w.onerror = (e) => { err = [e.error, e.target === w, e.message]; e.preventDefault(); }; w.postMessage(1); 0");
    top(&mut h, "0");
    // The worker has no handler for messages after the last test, so the page makes an error in it with a timer.
    top(&mut h, "var w2 = new Worker('data:text/javascript,setTimeout(() => { throw { secret: 1 }; }, 0)'); w2.onerror = (e) => { err = [e.error, e.target === w2, e.message]; e.preventDefault(); }; 0");
    assert_eq!(json(&mut h, "err"), r#"[null,true,"Uncaught [object Object]"]"#);
}

#[test]
fn a_document_of_another_origin_cannot_use_the_scripts_or_the_workers_of_the_page() {
    let mut h = pair("", None);
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    // The frame of b cannot make a worker from a script of a, and not from a blob URL of a.
    assert_eq!(frame(&mut h, "attempt(() => new Worker('http://a.test/eval.js'))"), "throws SecurityError");
    let blob = top(&mut h, "blobOfA");
    assert!(blob.starts_with("blob:http://a.test/"), "{blob}");
    assert_eq!(frame(&mut h, &format!("attempt(() => new Worker('{blob}'))")), "throws SecurityError");
    assert_eq!(frame(&mut h, &format!("fetch('{blob}').then(() => 'read', (e) => e.name).then((v) => {{ answer = v; }}); 0")), "0");
    assert_eq!(h.page.eval_in_frame(0, "answer").unwrap(), "TypeError");
    // The frame does not get the `Worker` object of the page.
    assert_eq!(frame(&mut h, "attempt(() => parent.w)"), "throws SecurityError");
    assert_eq!(frame(&mut h, "attempt(() => top.Worker)"), "throws SecurityError");
    // The worker of the frame has the origin of the frame.
    frame(&mut h, "var w = new Worker('/eval.js'); 0");
    assert_eq!(ask_frame(&mut h, "[origin, location.href]"), r#"["http://b.test","http://b.test/eval.js"]"#);
    // It does not read the data of a, and its requests do not have the cookie of a.
    h.net.take_requests();
    assert_eq!(ask_frame(&mut h, "fetch('http://a.test/private', { credentials: 'include' }).then((r) => r.text(), (e) => e.name)"), r#""TypeError""#);
    assert_eq!(ask_frame(&mut h, "fetch('http://a.test/private', { mode: 'no-cors' }).then(async (r) => [r.type, r.status, await r.text(), [...r.headers].length])"), r#"["opaque",0,"",0]"#);
    assert_eq!(ask_frame(&mut h, "(() => { const x = new XMLHttpRequest(); x.open('GET', 'http://a.test/private', false); try { x.send(); } catch (e) { return [e.name, x.responseText]; } return x.responseText; })()"), r#"["NetworkError",""]"#);
    assert_eq!(ask_frame(&mut h, "(() => { try { importScripts('http://a.test/private'); return 'ran'; } catch (e) { return [e.name, /private data/.test(e.message + e.stack)]; } })()"), r#"["NetworkError",false]"#);
    assert_eq!(ask_frame(&mut h, &format!("fetch('{blob}').then(() => 'read', (e) => e.name)")), r#""TypeError""#);
    assert_eq!(ask_frame(&mut h, &format!("(() => {{ try {{ new Worker('{blob}'); return 'made'; }} catch (e) {{ return e.name; }} }})()")), r#""SecurityError""#);
    assert_eq!(ask_frame(&mut h, "(() => { try { new Worker('http://a.test/eval.js'); return 'made'; } catch (e) { return e.name; } })()"), r#""SecurityError""#);
    for r in h.net.take_requests() {
        let cookie = r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("Cookie")).map(|(_, v)| v.clone());
        assert_eq!(cookie, None, "{}", r.url);
    }
    // The messages of the two workers do not mix.
    assert_eq!(ask_top(&mut h, "origin"), r#""http://a.test""#);
    assert_eq!(ask_frame(&mut h, "origin"), r#""http://b.test""#);
}

#[test]
fn a_broadcast_channel_of_a_worker_does_not_cross_an_origin() {
    let listen = "var heard = []; var bc = new BroadcastChannel('x'); bc.onmessage = (e) => heard.push([e.data, e.origin]);";
    let mut h = pair(&format!("<script>{listen} var w = new Worker('/eval.js');</script>"), None);
    top(&mut h, &format!("{listen} var w = new Worker('/eval.js'); 0"));
    // Each worker opens a channel with the name of the channels of the documents and keeps what it hears.
    let open = "(self.heard = [], self.bc = new BroadcastChannel('x'), bc.onmessage = (e) => heard.push([e.data, e.origin]), 0)";
    assert_eq!(ask_top(&mut h, open), "0");
    assert_eq!(ask_frame(&mut h, open), "0");
    ask_frame(&mut h, "(bc.postMessage('from the worker of b'), 0)");
    ask_top(&mut h, "(bc.postMessage('from the worker of a'), 0)");
    top(&mut h, "bc.postMessage('from a'); 0");
    frame(&mut h, "bc.postMessage('from b'); 0");
    // Each message stays in its origin, and its origin comes from the sender.
    assert_eq!(json(&mut h, "heard"), r#"[["from the worker of a","http://a.test"]]"#);
    assert_eq!(h.page.eval_in_frame(0, "JSON.stringify(heard)").unwrap(), r#"[["from the worker of b","http://b.test"]]"#);
    assert_eq!(ask_top(&mut h, "heard"), r#"[["from a","http://a.test"]]"#);
    assert_eq!(ask_frame(&mut h, "heard"), r#"[["from b","http://b.test"]]"#);
}

#[test]
fn an_error_of_a_worker_of_another_origin_does_not_go_to_the_page() {
    let mut h = pair("<script>var w = new Worker('data:text/javascript,' + encodeURIComponent(\"setTimeout(() => { throw new Error('the secret of b'); }, 0)\"));</script>", None);
    tick(&mut h);
    // The handler of the page did not see the error of the worker of the frame. The host got it.
    assert_eq!(json(&mut h, "seen"), "[]");
    let got = script_errors(&mut h);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, "Uncaught Error: the secret of b");
    assert!(got[0].1.starts_with("data:text/javascript"), "{:?}", got[0]);
}

#[test]
fn a_sandboxed_document_gets_no_worker_of_its_url_origin() {
    let mut h = pair("", Some("allow-scripts"));
    // The document of the frame has an opaque origin: a script of b is a script of another origin for it.
    assert_eq!(frame(&mut h, "attempt(() => new Worker('/eval.js'))"), "throws SecurityError");
    assert_eq!(frame(&mut h, "attempt(() => new Worker('http://b.test/eval.js'))"), "throws SecurityError");
    // A worker from a `data:` URL has an opaque origin also: it does not read the data of b, and it has no cookie.
    frame(&mut h, &format!("var w = new Worker('data:text/javascript,' + encodeURIComponent({})); 0", workers::quote(EVAL)));
    assert_eq!(ask_frame(&mut h, "[origin, typeof localStorage, typeof document]"), r#"["null","undefined","undefined"]"#);
    h.net.take_requests();
    assert_eq!(ask_frame(&mut h, "fetch('http://b.test/private', { credentials: 'include' }).then((r) => r.text(), (e) => e.name)"), r#""TypeError""#);
    let requests = h.net.take_requests();
    assert!(requests.iter().all(|r| r.headers.iter().all(|(n, _)| !n.eq_ignore_ascii_case("Cookie"))));
    assert!(requests.iter().all(|r| r.headers.iter().any(|(n, v)| n.eq_ignore_ascii_case("Origin") && v == "null")));
    // Without `allow-scripts`, no script runs, so no worker starts.
    let mut h = pair("<script>new Worker('data:text/javascript,postMessage(1)');</script>", Some(""));
    assert_eq!(h.page.worker_stats().started, 0);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_worker_with_an_opaque_origin_cannot_use_the_things_of_its_owner() {
    let mut h = pair("", None);
    top(&mut h, &format!("var w = new Worker('data:text/javascript,' + encodeURIComponent({})); 0", workers::quote(EVAL)));
    let blob = top(&mut h, "blobOfA");
    assert_eq!(ask_top(&mut h, "origin"), r#""null""#);
    assert_eq!(ask_top(&mut h, &format!("(() => {{ try {{ new Worker('{blob}'); return 'made'; }} catch (e) {{ return e.name; }} }})()")), r#""SecurityError""#);
    assert_eq!(ask_top(&mut h, &format!("fetch('{blob}').then(() => 'read', (e) => e.name)")), r#""TypeError""#);
    assert_eq!(ask_top(&mut h, "fetch('http://a.test/private').then((r) => r.text(), (e) => e.name)"), r#""TypeError""#);
    // It makes a worker from a `data:` URL, and that worker has an opaque origin of its own.
    assert_eq!(ask_top(&mut h, "new Promise((r) => { const v = new Worker('data:text/javascript,postMessage(origin)'); v.onmessage = (e) => r(e.data); })"), r#""null""#);
}

/// A byte stream of a worker: the worker replaces the functions that the stream needs, and the stream does not
/// call them. The buffer that the stream took is detached, and the worker cannot send it.
#[test]
fn a_byte_stream_of_a_worker_uses_no_function_that_the_worker_changed() {
    let mut h = pair("", None);
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    let code = "(async () => {
      const seen = [];
      const was = ArrayBuffer.prototype.transferToFixedLength, then = Promise.prototype.then, U8 = Uint8Array;
      ArrayBuffer.prototype.transferToFixedLength = function () { seen[seen.length] = 'transfer'; return was.call(this); };
      Promise.prototype.then = function (...a) { seen[seen.length] = 'then'; return Reflect.apply(then, this, a); };
      globalThis.Uint8Array = function () { seen[seen.length] = 'Uint8Array'; };
      let ctl;
      const s = new ReadableStream({ type: 'bytes', start(c) { ctl = c; } });
      const chunk = new U8([1, 2, 3]);
      ctl.enqueue(chunk);
      const x = await s.getReader({ mode: 'byob' }).read(new U8(2));
      let taken = 'sent';
      try { postMessage(chunk, [chunk.buffer]); } catch (e) { taken = e.name; }
      return [x.value[0], x.value[1], chunk.byteLength, taken, seen];
    })()";
    assert_eq!(ask_top(&mut h, code), r#"[1,2,0,"DataCloneError",[]]"#);
}

/// The canvas of a worker. A canvas and a bitmap go only where the sender sends them, a window of another origin
/// gets no canvas, and the functions of a worker that the worker changed do not take part in a message.
#[test]
fn a_canvas_and_a_bitmap_of_a_worker_stay_with_their_receiver() {
    let mut h = pair("", None);
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    frame(&mut h, "var w = new Worker('/eval.js'); 0");
    // A window of another origin takes no transfer: the canvas stays with the page.
    assert_eq!(
        top(&mut h, "var o = new OffscreenCanvas(3, 2); var c = document.createElement('canvas'); var p = c.transferControlToOffscreen();
          [attempt(() => frames[0].postMessage(o, '*', [o])), attempt(() => frames[0].postMessage(p, '*', [p])), attempt(() => frames[0].postMessage({ o }, '*')), o.width, p.width].join()"),
        "throws DataCloneError,throws DataCloneError,throws DataCloneError,3,300"
    );
    // The worker of the frame of the other origin has no canvas and no bitmap of the page.
    top(&mut h, "var bitmap = (o.getContext('2d'), o.transferToImageBitmap()); w.postMessage('globalThis.got = []; onmessage = (e) => { got.push(e.data); postMessage(got.length); }; 0'); 0");
    top(&mut h, "w.onmessage = (e) => { answer = e.data; }; w.postMessage({ bitmap, p }, [p]); 0");
    assert_eq!(json(&mut h, "answer"), "1");
    assert_eq!(ask_frame(&mut h, "[typeof got, Object.getOwnPropertyNames(self).filter((k) => /bitmap|canvas|got/i.test(k) && !/^(ImageBitmap|OffscreenCanvas|Canvas|createImageBitmap)/.test(k))]"), r#"["undefined",[]]"#);
    // A worker that changed its built-in functions sends a canvas: the page gets it, and the functions of the
    // worker did not run in the message.
    top(&mut h, "var c2 = document.createElement('canvas'); c2.width = 4; c2.height = 4; var p2 = c2.transferControlToOffscreen(); var w2 = new Worker('/eval.js'); var back; w2.onmessage = (e) => { back = e.data; }; 0");
    top(
        &mut h,
        "w2.postMessage(`globalThis.seen = []; const map = Array.prototype.map; Array.prototype.map = function (...a) { seen.push('map'); return Reflect.apply(map, this, a); };
          const push = Array.prototype.push; JSON.stringify = () => { seen[seen.length] = 'stringify'; return '[]'; };
          onmessage = (e) => { const canvas = e.data; try { postMessage({ canvas, seen }, [canvas]); } catch (x) { postMessage('throws ' + x.name); } }; 0`); 0",
    );
    top(&mut h, "w2.postMessage(p2, [p2]); 0");
    assert_eq!(json(&mut h, "[back.canvas instanceof OffscreenCanvas, back.canvas.width, back.seen]"), "[true,4,[]]");
}

/// The bitmaps of the worker of a foreign document hold at most one half of the memory of the canvases.
#[test]
fn the_canvases_of_a_worker_of_a_foreign_document_hold_one_half_of_the_memory() {
    let mut h = pair("", None);
    h.page.set_canvas_limit(1024 * 1024);
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    frame(&mut h, "var w = new Worker('/eval.js'); 0");
    let fill = "(() => { globalThis.list = globalThis.list || []; let n = 0; for (let i = 0; i < 12; i++) { const o = new OffscreenCanvas(200, 160); o.getContext('2d').fillRect(0, 0, 1, 1); try { list.push(o.transferToImageBitmap()); n++; } catch (e) { break; } } return n; })()";
    // One bitmap has 128 000 bytes: the worker of the frame gets four, and the worker of the page gets the others.
    let before = h.page.canvas_memory();
    assert_eq!(ask_frame(&mut h, fill), "4");
    assert_eq!(h.page.canvas_memory() - before, 4 * 128_000);
    assert_eq!(ask_top(&mut h, fill), "4");
    assert_eq!(ask_frame(&mut h, "createImageBitmap(new ImageData(200, 160)).then(() => 'a bitmap', (e) => e.name)"), r#""InvalidStateError""#);
    // The worker of the frame goes away: its memory comes back.
    frame(&mut h, "w.terminate(); 0");
    tick(&mut h);
    assert_eq!(h.page.canvas_memory() - before, 4 * 128_000);
    assert_eq!(ask_top(&mut h, fill), "4");
    let _ = errors(&mut h);
}

/// The copies of the small interfaces (`DOMRect`, `ImageData`, and the others) are records of the message. A worker cannot
/// write such a record itself, and a changed `Object.prototype` of the receiver does not see the values.
#[test]
fn a_worker_cannot_write_the_record_of_an_interface() {
    let mut h = pair("", None);
    top(&mut h, "globalThis.w = new Worker('/eval.js'); 0");
    top(
        &mut h,
        "globalThis.leaks = []; for (const k of ['0', '1', '2', 'x', 'y', 'width', 'height', 'data']) Object.defineProperty(Object.prototype, k, { configurable: true, get() { return undefined; }, set(v) { leaks.push(k); } });
         ask(w, `[['Interface', 'DOMRect', [1, 2, 3, 4]], ['Interface', 'ImageData', [9, 9, 'srgb', 1]], { Interface: 'Window' }, new DOMRect(1, 2, 3, 4)]`); 0",
    );
    let seen = top(
        &mut h,
        "for (const k of ['0', '1', '2', 'x', 'y', 'width', 'height', 'data']) delete Object.prototype[k];
         JSON.stringify([Array.isArray(answer[0]), answer[0][1], Array.isArray(answer[1]), Object.getPrototypeOf(answer[2]) === Object.prototype, answer[3] instanceof DOMRect, answer[3].right, leaks])",
    );
    assert_eq!(seen, r#"[true,"DOMRect",true,true,true,4,[]]"#);
}
