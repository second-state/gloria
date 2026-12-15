//! Readable byte streams of the Streams Standard: `ReadableByteStreamController`, `ReadableStreamBYOBReader`,
//! `ReadableStreamBYOBRequest`, the tee of a byte stream, and the byte streams of `Blob.stream()` and of a body.
//! The cases follow the semantics of `readable-byte-streams/general.any.js` of the web platform tests.

mod common;

use common::{harness, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

const PAGE: &str = r#"<!doctype html><script>
const failure = (promise) => promise.then(() => 'no error', (e) => (e && e.name) || String(e));
const thrown = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };
const turns = async (count = 30) => { for (let i = 0; i < count; i++) await null; };
const list = (view) => Array.from(new Uint8Array(view.buffer, view.byteOffset, view.byteLength));
</script>"#;

fn page() -> Harness {
    harness(PAGE)
}

fn run(h: &mut Harness, body: &str) -> String {
    h.page
        .eval(&format!(
            "globalThis.result = 'pending'; (async () => {{ {body} }})().then((v) => {{ result = JSON.stringify(v); }}, (e) => {{ result = 'error ' + (e && e.name) + ': ' + (e && e.message); }}); 0"
        ))
        .unwrap_or_else(|e| panic!("{body}: {e}"));
    h.settle();
    h.page.eval("result").unwrap()
}

/// The lines of the console log about errors that no code handled.
fn unhandled(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().map(|m| m.text).filter(|t| t.contains("Uncaught")).collect()
}

#[test]
fn a_default_reader_gets_the_chunks_of_a_byte_stream() {
    let mut h = page();
    let got = run(
        &mut h,
        "let ctl;
         const s = new ReadableStream({ type: 'bytes', start(c) { ctl = c; } });
         const before = ctl.desiredSize;
         const chunk = new Uint8Array([1, 2, 3]);
         ctl.enqueue(chunk);
         // The stream takes the buffer of the chunk: the view of the script is now empty.
         const taken = [chunk.buffer.detached, chunk.byteLength, ctl.desiredSize];
         ctl.enqueue(new Uint16Array([0x0504]));
         const r = s.getReader();
         const a = await r.read(), b = await r.read();
         ctl.close();
         const c = await r.read();
         return [String(ctl), ctl instanceof ReadableByteStreamController, before, taken, a.value.constructor.name, list(a.value), a.done,
           list(b.value), c.done, c.value, ctl.byobRequest, ctl.desiredSize, await r.closed]",
    );
    assert_eq!(
        got,
        r#"["[object ReadableByteStreamController]",true,0,[true,0,-3],"Uint8Array",[1,2,3],false,[4,5],true,null,null,0,null]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn a_byob_read_fills_the_view_of_the_reader() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         const s = new ReadableStream({ type: 'bytes', pull(c) {
           const q = c.byobRequest, v = q.view;
           log.push(String(q) + ' ' + v.constructor.name + ' ' + v.byteOffset + ' ' + v.byteLength + ' ' + (c.byobRequest === q));
           v[0] = 7; v[1] = 8;
           q.respond(2);
           log.push(String(q.view) + ' ' + c.byobRequest);
         } });
         const r = s.getReader({ mode: 'byob' });
         const buffer = new ArrayBuffer(8);
         const { value, done } = await r.read(new Uint8Array(buffer, 2, 4));
         return [String(r), r instanceof ReadableStreamBYOBReader, log, value.constructor.name, value.byteOffset, value.byteLength, list(value),
           value.buffer.byteLength, buffer.byteLength, done]",
    );
    assert_eq!(
        got,
        r#"["[object ReadableStreamBYOBReader]",true,["[object ReadableStreamBYOBRequest] Uint8Array 2 4 true","null null"],"Uint8Array",2,2,[7,8],8,0,false]"#
    );
}

#[test]
fn a_byob_read_takes_bytes_from_the_queue_and_keeps_the_type_of_the_view() {
    let mut h = page();
    let got = run(
        &mut h,
        "const s = new ReadableStream({ type: 'bytes', start(c) { c.enqueue(new Uint8Array([1, 2, 3, 4, 5])); c.close(); } });
         const r = s.getReader({ mode: 'byob' });
         const a = await r.read(new Uint16Array(1));
         const b = await r.read(new DataView(new ArrayBuffer(4)));
         const c = await r.read(new Uint8Array(2));
         return [a.value.constructor.name, Array.from(a.value), b.value.constructor.name, b.value.byteLength, b.value.getUint8(0), b.value.getUint8(2),
           c.done, c.value.constructor.name, c.value.byteLength, c.value.buffer.byteLength]",
    );
    assert_eq!(got, r#"["Uint16Array",[513],"DataView",3,3,5,true,"Uint8Array",0,2]"#);
}

#[test]
fn a_byob_read_with_min_waits_for_the_minimum() {
    let mut h = page();
    let got = run(
        &mut h,
        "let ctl;
         const s = new ReadableStream({ type: 'bytes', start(c) { ctl = c; } });
         const r = s.getReader({ mode: 'byob' });
         const errors = [await failure(r.read(new Uint16Array(2), { min: 3 })), await failure(r.read(new Uint8Array(2), { min: 0 })),
           await failure(r.read(new DataView(new ArrayBuffer(2)), { min: 3 })), await failure(r.read(new Uint8Array(2), { min: -1 })),
           await failure(r.read(new Uint8Array(2), { min: NaN }))];
         let got = null;
         r.read(new Uint16Array(4), { min: 3 }).then((x) => { got = x; });
         ctl.enqueue(new Uint8Array([1]));
         await turns();
         const after1 = got;
         ctl.enqueue(new Uint8Array([2, 3, 4]));
         await turns();
         const after4 = got;
         ctl.enqueue(new Uint8Array([5, 6, 7]));
         await turns();
         // The odd byte stays in the queue for the next read.
         const rest = await r.read(new Uint8Array(4));
         return [errors, after1, after4, got.value.constructor.name, Array.from(got.value), got.value.buffer.byteLength, list(rest.value)]",
    );
    assert_eq!(got, r#"[["RangeError","TypeError","RangeError","TypeError","TypeError"],null,null,"Uint16Array",[513,1027,1541],8,[7]]"#);
}

#[test]
fn respond_with_new_view_gives_the_bytes_of_another_view_of_the_buffer() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         const s = new ReadableStream({ type: 'bytes', pull(c) {
           const q = c.byobRequest, v = q.view;
           log.push(thrown(() => q.respondWithNewView(new Uint8Array(v.buffer, v.byteOffset + 1, 1))));
           log.push(thrown(() => q.respondWithNewView(new Uint8Array(3))));
           log.push(thrown(() => q.respondWithNewView(new Uint8Array(v.buffer, v.byteOffset, 0))));
           log.push(thrown(() => q.respondWithNewView({})));
           const nv = new Uint8Array(v.buffer, v.byteOffset, 3);
           nv.set([9, 8, 7]);
           q.respondWithNewView(nv);
           log.push(nv.byteLength, thrown(() => q.respond(1)), thrown(() => q.respondWithNewView(new Uint8Array(1))));
         } });
         const r = s.getReader({ mode: 'byob' });
         const x = await r.read(new Uint8Array(5));
         return [log, list(x.value), x.value.buffer.byteLength]",
    );
    assert_eq!(got, r#"[["RangeError","RangeError","TypeError","TypeError",0,"TypeError","TypeError"],[9,8,7],5]"#);
}

#[test]
fn auto_allocate_chunk_size_gives_a_request_to_a_default_reader() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         const s = new ReadableStream({ type: 'bytes', autoAllocateChunkSize: 16, pull(c) {
           const v = c.byobRequest.view;
           log.push(v.byteOffset + ' ' + v.byteLength + ' ' + v.buffer.byteLength);
           v.set([1, 2, 3]);
           c.byobRequest.respond(3);
         } });
         const r = s.getReader();
         const x = await r.read();
         const errors = [thrown(() => new ReadableStream({ type: 'bytes', autoAllocateChunkSize: 0 })),
           thrown(() => new ReadableStream({ autoAllocateChunkSize: Infinity })), thrown(() => new ReadableStream({ type: 'bytes', autoAllocateChunkSize: -1 })),
           thrown(() => new ReadableStream({ type: 'bytes' }, { size() { return 1; } })), thrown(() => new ReadableStream({ type: 'other' })),
           thrown(() => new ReadableStream({ type: 'bytes' }, { highWaterMark: -1 }))];
         return [log, list(x.value), x.value.buffer.byteLength, errors]",
    );
    assert_eq!(got, r#"[["0 16 16"],[1,2,3],16,["TypeError","TypeError","TypeError","RangeError","TypeError","RangeError"]]"#);
}

#[test]
fn a_close_with_a_pending_read_needs_a_respond_of_zero() {
    let mut h = page();
    let got = run(
        &mut h,
        "let ctl;
         const s = new ReadableStream({ type: 'bytes', start(c) { ctl = c; } });
         const r = s.getReader({ mode: 'byob' });
         let got = null;
         r.read(new Uint8Array(4)).then((x) => { got = x; });
         await turns();
         ctl.close();
         const q = ctl.byobRequest;
         const before = got;
         const errors = [thrown(() => ctl.close()), thrown(() => ctl.enqueue(new Uint8Array(1))), thrown(() => q.respond(1))];
         q.respond(0);
         await turns();
         // A read after the close gives an empty view at once.
         const later = await r.read(new Uint8Array(2));
         return [before, errors, got.done, got.value.byteLength, got.value.buffer.byteLength, later.done, later.value.byteLength, await r.closed]",
    );
    assert_eq!(got, r#"[null,["TypeError","TypeError","TypeError"],true,0,4,true,0,null]"#);
}

#[test]
fn a_close_with_a_part_of_an_element_is_an_error() {
    let mut h = page();
    let got = run(
        &mut h,
        "let ctl;
         const s = new ReadableStream({ type: 'bytes', start(c) { ctl = c; } });
         const r = s.getReader({ mode: 'byob' });
         const read = failure(r.read(new Uint16Array(2)));
         await turns();
         ctl.byobRequest.respond(1);
         const closing = thrown(() => ctl.close());
         // The same for bytes in the queue: a read of a whole element cannot complete.
         let ctl2;
         const s2 = new ReadableStream({ type: 'bytes', start(c) { ctl2 = c; } });
         ctl2.enqueue(new Uint8Array([1]));
         ctl2.close();
         const r2 = s2.getReader({ mode: 'byob' });
         return [closing, await read, await failure(r.closed), ctl.desiredSize, await failure(r2.read(new Uint16Array(1))), await failure(r2.closed)]",
    );
    assert_eq!(got, r#"["TypeError","TypeError","TypeError",null,"TypeError","TypeError"]"#);
}

#[test]
fn an_error_rejects_the_reads_and_the_closed_promise() {
    let mut h = page();
    let got = run(
        &mut h,
        "let ctl;
         const s = new ReadableStream({ type: 'bytes', start(c) { ctl = c; } });
         const r = s.getReader({ mode: 'byob' });
         const reads = [failure(r.read(new Uint8Array(2))), failure(r.read(new Uint8Array(2)))];
         await turns();
         const q = ctl.byobRequest;
         ctl.error(new RangeError('bad'));
         const after = [ctl.desiredSize, ctl.byobRequest, q.view, thrown(() => q.respond(1)), thrown(() => ctl.enqueue(new Uint8Array(1))), thrown(() => ctl.close())];
         ctl.error(new TypeError('second'));
         const pulls = new ReadableStream({ type: 'bytes', start() { return Promise.reject(new SyntaxError('start')); } });
         return [await reads[0], await reads[1], await failure(r.closed), await failure(r.read(new Uint8Array(1))), after, await failure(pulls.getReader().closed)]",
    );
    assert_eq!(got, r#"["RangeError","RangeError","RangeError","RangeError",[null,null,null,"TypeError","TypeError","TypeError"],"SyntaxError"]"#);
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn a_cancel_ends_the_pending_reads_and_the_request() {
    let mut h = page();
    let got = run(
        &mut h,
        "let ctl;
         const log = [];
         const s = new ReadableStream({ type: 'bytes', start(c) { ctl = c; }, cancel(reason) { log.push('cancel ' + reason + ' ' + ctl.byobRequest); } });
         const r = s.getReader({ mode: 'byob' });
         const read = r.read(new Uint8Array(3));
         await turns();
         const q = ctl.byobRequest;
         const canceled = await r.cancel('why');
         const x = await read;
         // A cancel of a byte stream without a reader empties its queue.
         const log2 = [];
         let ctl2;
         const s2 = new ReadableStream({ type: 'bytes', start(c) { ctl2 = c; c.enqueue(new Uint8Array(4)); }, cancel() { log2.push(ctl2.desiredSize); } });
         await s2.cancel();
         return [log, canceled, x.done, x.value, q.view, ctl.byobRequest, await r.closed, log2, s.locked]",
    );
    assert_eq!(got, r#"[["cancel why null"],null,true,null,null,null,null,[0],true]"#);
}

#[test]
fn the_tee_of_a_byte_stream_gives_two_copies() {
    let mut h = page();
    let got = run(
        &mut h,
        "const s = new ReadableStream({ type: 'bytes', start(c) { c.enqueue(new Uint8Array([1, 2])); c.enqueue(new Uint8Array([3])); c.close(); } });
         const [a, b] = s.tee();
         const types = [String(a.getReader), a.locked, s.locked];
         const ra = a.getReader({ mode: 'byob' }), rb = b.getReader();
         const x1 = await ra.read(new Uint8Array(4));
         const y1 = await rb.read();
         const shared = x1.value.buffer === y1.value.buffer;
         y1.value[0] = 99;
         const x2 = await ra.read(new Uint8Array(4));
         const y2 = await rb.read();
         return [types[1], types[2], list(x1.value), list(y1.value), shared, x2.done, x2.value.byteLength, y2.done, await ra.closed, await rb.closed]",
    );
    assert_eq!(got, r#"[false,true,[1,2,3],[99,2,3],false,true,0,true,null,null]"#);
    // A source that answers each request: each branch gets each byte. A cancel of both branches cancels the
    // stream with the two reasons.
    let got = run(
        &mut h,
        "let n = 0;
         const log = [];
         const s = new ReadableStream({ type: 'bytes', autoAllocateChunkSize: 2, pull(c) {
           if (n === 3) { c.close(); c.byobRequest.respond(0); return; }
           c.byobRequest.view[0] = 10 + n++;
           c.byobRequest.respond(1);
         }, cancel(reason) { log.push(reason); } });
         const [a, b] = s.tee();
         const ra = a.getReader({ mode: 'byob' }), rb = b.getReader({ mode: 'byob' });
         const out = [];
         for (;;) {
           const x = await ra.read(new Uint8Array(1));
           if (x.done) break;
           out.push('a' + x.value[0]);
         }
         for (;;) {
           const x = await rb.read(new Uint8Array(8));
           if (x.done) break;
           out.push('b' + list(x.value).join(''));
         }
         const s2 = new ReadableStream({ type: 'bytes', cancel(reason) { log.push(reason); } });
         const [c, d] = s2.tee();
         const both = Promise.all([c.cancel('x'), d.cancel('y')]);
         await both;
         return [out, log]",
    );
    assert_eq!(got, r#"[["a10","a11","a12","b101112"],[["x","y"]]]"#);
}

#[test]
fn a_detached_or_empty_buffer_is_an_error() {
    let mut h = page();
    let got = run(
        &mut h,
        "let ctl;
         const s = new ReadableStream({ type: 'bytes', start(c) { ctl = c; } });
         const gone = new ArrayBuffer(4);
         const view = new Uint8Array(gone);
         gone.transfer();
         const r = s.getReader({ mode: 'byob' });
         const out = [thrown(() => ctl.enqueue(view)), thrown(() => ctl.enqueue(new Uint8Array(0))), thrown(() => ctl.enqueue(new Uint8Array(new ArrayBuffer(4), 4))),
           thrown(() => ctl.enqueue('text')), thrown(() => ctl.enqueue(new ArrayBuffer(2))),
           await failure(r.read(view)), await failure(r.read(new Uint8Array(0))), await failure(r.read(new Uint8Array(new ArrayBuffer(2), 2))),
           await failure(r.read(new ArrayBuffer(2))), await failure(r.read(new Uint8Array(new ArrayBuffer(2, { maxByteLength: 4 }))))];
         if (typeof SharedArrayBuffer === 'function') out.push(thrown(() => ctl.enqueue(new Uint8Array(new SharedArrayBuffer(2)))));
         else out.push('TypeError');
         // The source moves the buffer of the request away: the request cannot answer.
         const read = failure(r.read(new Uint8Array(4)));
         await turns();
         const q = ctl.byobRequest;
         q.view.buffer.transfer();
         out.push(thrown(() => q.respond(1)), thrown(() => q.respondWithNewView(q.view)), thrown(() => ctl.enqueue(new Uint8Array(1))));
         ctl.error('end');
         out.push(await read);
         return out",
    );
    assert_eq!(
        got,
        r#"["TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","end"]"#
    );
}

#[test]
fn a_release_of_the_lock_rejects_the_pending_reads() {
    let mut h = page();
    let got = run(
        &mut h,
        "let ctl;
         const s = new ReadableStream({ type: 'bytes', start(c) { ctl = c; } });
         const r = s.getReader({ mode: 'byob' });
         const read = failure(r.read(new Uint8Array(4)));
         await turns();
         const q = ctl.byobRequest;
         r.releaseLock();
         const out = [await read, await failure(r.closed), await failure(r.read(new Uint8Array(1))), s.locked, r.releaseLock()];
         // The request stays: its bytes go into the queue for the next reader.
         q.view.set([5, 6]);
         q.respond(2);
         const r2 = s.getReader();
         const x = await r2.read();
         out.push(list(x.value), ctl.byobRequest);
         // A default reader with a pending read, then a BYOB reader.
         const pending = failure(r2.read());
         await turns();
         r2.releaseLock();
         out.push(await pending);
         const r3 = s.getReader({ mode: 'byob' });
         const got = r3.read(new Uint8Array(2));
         ctl.enqueue(new Uint8Array([8]));
         out.push(list((await got).value), thrown(() => s.getReader()), thrown(() => new ReadableStreamBYOBReader(s)),
           thrown(() => new ReadableStream().getReader({ mode: 'byob' })), thrown(() => new ReadableStreamBYOBReader(new ReadableStream())),
           thrown(() => new ReadableByteStreamController()), thrown(() => new ReadableStreamBYOBRequest()));
         return out",
    );
    assert_eq!(got, r#"["TypeError","TypeError","TypeError",false,null,[5,6],null,"TypeError",[8],"TypeError","TypeError","TypeError","TypeError","TypeError","TypeError"]"#);
}

#[test]
fn a_blob_and_a_body_are_byte_streams() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/data"), ScriptedResponse::new(200, "text/plain", b"network"));
    let got = run(
        &mut h,
        "const text = (view) => new TextDecoder().decode(view);
         const byob = async (stream, size) => {
           const r = stream.getReader({ mode: 'byob' });
           const out = [];
           for (;;) {
             const x = await r.read(new Uint8Array(size));
             if (x.done) return out;
             out.push(text(x.value));
           }
         };
         const blob = await byob(new Blob(['hello']).stream(), 3);
         const body = await byob(new Response('abcd').body, 3);
         const net = await byob((await fetch('/data')).body, 4);
         // A clone of a body is a tee of the byte stream.
         const response = new Response('copy');
         const copy = response.clone();
         const both = [await response.text(), await byob(copy.body, 8)];
         const used = new Response('x');
         await used.text();
         const after = await used.body.getReader({ mode: 'byob' }).read(new Uint8Array(1));
         return [blob, body, net, both, await new Response(new Blob(['ab']).stream()).text(), after.done]",
    );
    assert_eq!(got, r#"[["hel","lo"],["abc","d"],["netw","ork"],["copy",["copy"]],"ab",true]"#);
}

/// The attack: a script replaces the functions that a byte stream needs and gives its views own members. The
/// results stay the same, and no replaced function runs.
#[test]
fn a_changed_built_in_does_not_change_a_byte_stream() {
    let mut h = page();
    h.page
        .eval(
            "var seen = [];
             var result = 'pending';
             var U8 = Uint8Array;
             var typed = Object.getPrototypeOf(U8.prototype);
             var bufferOf = Object.getOwnPropertyDescriptor(typed, 'buffer').get, sizeOf = Object.getOwnPropertyDescriptor(typed, 'byteLength').get;
             // The script does not call a replaced function itself: `seen` gets only the calls of the bindings.
             var note = (k) => { seen[seen.length] = k; };
             (() => {
               const spy = (o, k) => { const was = o[k]; o[k] = function (...a) { note(k); return Reflect.apply(was, this, a); }; };
               spy(ArrayBuffer.prototype, 'transfer');
               spy(ArrayBuffer.prototype, 'transferToFixedLength');
               spy(ArrayBuffer.prototype, 'slice');
               spy(Promise.prototype, 'then');
               spy(Promise, 'resolve');
               spy(typed, 'set');
               spy(typed, 'slice');
               spy(Array.prototype, 'push');
               spy(Array.prototype, 'shift');
               for (const k of ['buffer', 'byteOffset', 'byteLength', 'length']) {
                 const d = Object.getOwnPropertyDescriptor(typed, k);
                 Object.defineProperty(typed, k, { get() { note(k); return d.get.call(this); }, configurable: true });
               }
               globalThis.Uint8Array = function () { note('Uint8Array'); };
               globalThis.ArrayBuffer = function () { note('ArrayBuffer'); };
             })();
             const own = (view) => {
               for (const k of ['buffer', 'byteOffset', 'byteLength', 'length']) Object.defineProperty(view, k, { get() { note('own ' + k); return 0; } });
               return view;
             };
             (async () => {
               try {
                 const out = [];
                 const say = (...a) => { for (const v of a) out[out.length] = v; };
                 let ctl;
                 const s = new ReadableStream({ type: 'bytes', autoAllocateChunkSize: 4, start(c) { ctl = c; } });
                 ctl.enqueue(own(new U8([1, 2, 3])));
                 const r = s.getReader({ mode: 'byob' });
                 const a = await r.read(own(new U8(2)));
                 say(a.value[0], a.value[1]);
                 const b = r.read(own(new U8(4)), { min: 2 });
                 ctl.byobRequest.view[0] = 9;
                 ctl.byobRequest.respond(1);
                 const x = await b;
                 say(x.value[0], x.value[1], x.done);
                 const c = r.read(own(new U8(4)));
                 ctl.byobRequest.respondWithNewView(own(new U8(bufferOf.call(ctl.byobRequest.view), 0, 1)));
                 say(sizeOf.call((await c).value));
                 r.releaseLock();
                 const [t1, t2] = new Blob(['xyz']).stream().tee();
                 const d = await t1.getReader().read();
                 const e = await t2.getReader({ mode: 'byob' }).read(own(new U8(8)));
                 say(d.value[2], e.value[0]);
                 result = out.join(' ');
               } catch (e) {
                 result = 'error ' + e;
               }
             })();
             0",
        )
        .unwrap();
    h.settle();
    assert_eq!(h.page.eval("result").unwrap(), "1 2 3 9 false 1 122 120");
    assert_eq!(h.page.eval("seen.join()").unwrap(), "");
}
