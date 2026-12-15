//! The Streams Standard: `ReadableStream`, `WritableStream`, `TransformStream`, pipes, the body of a response as
//! a stream, and the text streams.

mod common;

use common::{harness, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

const PAGE: &str = r#"<!doctype html><script>
const failure = (promise) => promise.then(() => 'no error', (e) => (e && e.name) || String(e));
const thrown = (f) => { try { f(); return 'no error'; } catch (e) { return e.name; } };
const turns = async (count = 30) => { for (let i = 0; i < count; i++) await null; };
// A stream of the values, and the log of the calls of its source.
function source(values, log = [], mark = 1) {
  let i = 0;
  return new ReadableStream({
    pull(c) { log.push('pull'); if (i < values.length) c.enqueue(values[i++]); else c.close(); },
    cancel(reason) { log.push('cancel ' + reason); },
  }, { highWaterMark: mark });
}
// A sink that keeps its chunks, and the log of its calls.
function sink(log, options = {}) {
  return new WritableStream({
    write(chunk) { log.push('write ' + chunk); return options.slow; },
    close() { log.push('close'); },
    abort(reason) { log.push('abort ' + reason); },
  }, options.strategy);
}
async function all(stream) { const out = []; for await (const v of stream) out.push(v); return out; }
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
fn a_reader_gets_the_chunks_in_order() {
    let mut h = page();
    let got = run(
        &mut h,
        "const s = new ReadableStream({ start(c) { c.enqueue('a'); c.enqueue('b'); c.close(); } });
         const before = s.locked;
         const r = s.getReader();
         const out = [before, s.locked, await r.read(), await r.read(), await r.read(), await r.read(), await r.closed];
         r.releaseLock();
         out.push(s.locked, String(s), String(r), r instanceof ReadableStreamDefaultReader, await failure(r.read()), await failure(r.closed));
         return out",
    );
    assert_eq!(
        got,
        r#"[false,true,{"value":"a","done":false},{"value":"b","done":false},{"done":true},{"done":true},null,false,"[object ReadableStream]","[object ReadableStreamDefaultReader]",true,"TypeError","TypeError"]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn the_source_is_pulled_when_the_queue_has_room() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         let controller;
         const s = new ReadableStream({
           start(c) { controller = c; log.push('start ' + c.desiredSize); },
           pull(c) { log.push('pull ' + c.desiredSize); c.enqueue(new Uint8Array(4)); },
         }, new ByteLengthQueuingStrategy({ highWaterMark: 10 }));
         await turns();
         // The queue has 12 bytes: three pulls, and no pull after that.
         log.push('size ' + controller.desiredSize);
         const r = s.getReader();
         await r.read();
         await turns();
         log.push('size ' + controller.desiredSize);
         // A stream with the mark 0 is pulled for a read only.
         const lazy = [];
         const z = source([1, 2], lazy, 0);
         await turns();
         lazy.push('read');
         const zr = z.getReader();
         await zr.read();
         await turns();
         return [log, lazy]",
    );
    assert_eq!(got, r#"[["start 10","pull 10","pull 6","pull 2","size -2","pull 2","size -2"],["read","pull"]]"#);
}

#[test]
fn a_cancel_and_an_error_end_the_stream() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         const s = source([1, 2, 3], log);
         const r = s.getReader();
         await r.read();
         const pending = r.read().then(() => r.read());
         await r.cancel('stop');
         const out = [log.filter((l) => l.startsWith('cancel')), await pending, await failure(s.cancel())];
         r.releaseLock();
         out.push(await s.cancel());
         // An error of the controller.
         let c2;
         const e = new ReadableStream({ start(c) { c2 = c; c.enqueue(1); } });
         const er = e.getReader();
         c2.error(new RangeError('bad'));
         out.push(await failure(er.read()), await failure(er.closed), thrown(() => c2.enqueue(2)), thrown(() => c2.close()), c2.desiredSize);
         // An error that the source throws, and a promise of `pull` that is rejected.
         out.push(thrown(() => new ReadableStream({ start() { throw new RangeError('start'); } })));
         out.push(await failure(new ReadableStream({ pull() { return Promise.reject(new SyntaxError('pull')); } }).getReader().read()));
         out.push(await failure(new ReadableStream({ start() { return Promise.reject(new EvalError('start')); } }).getReader().read()));
         // A stream with a reader has one reader only.
         out.push(thrown(() => e.getReader()), await failure(e.cancel()), thrown(() => e.tee()), thrown(() => e.values()));
         return out",
    );
    assert_eq!(
        got,
        r#"[["cancel stop"],{"done":true},"TypeError",null,"RangeError","RangeError","TypeError","TypeError",null,"RangeError","SyntaxError","EvalError","TypeError","TypeError","TypeError","TypeError"]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn the_arguments_of_the_constructors_are_checked() {
    let mut h = page();
    let got = run(
        &mut h,
        "return [
           thrown(() => new ReadableStream(1)), thrown(() => new ReadableStream({ pull: 1 })), thrown(() => new ReadableStream({ type: 'text' })),
           thrown(() => new ReadableStream({}, { highWaterMark: -1 })), thrown(() => new ReadableStream({}, { highWaterMark: NaN })),
           thrown(() => new ReadableStream({}, { size: 1 })), thrown(() => new ReadableStream(null)), thrown(() => new ReadableStream(undefined, null)),
           thrown(() => new WritableStream({ type: 'bytes' })), thrown(() => new WritableStream({ write: 1 })),
           thrown(() => new TransformStream({ readableType: 'bytes' })), thrown(() => new TransformStream({ transform: 1 })),
           thrown(() => new ReadableStreamDefaultController()), thrown(() => new WritableStreamDefaultController()), thrown(() => new TransformStreamDefaultController()),
           thrown(() => new ReadableStreamDefaultReader({})), thrown(() => new WritableStreamDefaultWriter({})), thrown(() => ReadableStream()),
           thrown(() => new CountQueuingStrategy()), new CountQueuingStrategy({ highWaterMark: 4 }).highWaterMark, new CountQueuingStrategy({ highWaterMark: 4 }).size(9),
           new ByteLengthQueuingStrategy({ highWaterMark: 4 }).size(new Uint8Array(3)), CountQueuingStrategy.name,
           // The size of a chunk must be a number.
           thrown(() => new ReadableStream({ start(c) { c.enqueue(1); } }, { size: () => -1 })),
         ]",
    );
    assert_eq!(
        got,
        r#"["TypeError","TypeError","TypeError","RangeError","RangeError","TypeError","no error","no error","RangeError","TypeError","RangeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError",4,1,3,"CountQueuingStrategy","RangeError"]"#
    );
}

/// A byte stream is not implemented: the constructor says so, and no partial interface is defined.
#[test]
fn a_byte_stream_is_not_supported() {
    let mut h = page();
    let got = run(
        &mut h,
        "let error;
         try { new ReadableStream({ type: 'bytes' }); } catch (e) { error = e; }
         const s = new Blob(['abc']).stream();
         return [error instanceof DOMException, error.name, typeof ReadableStreamBYOBReader, typeof ReadableByteStreamController, typeof ReadableStreamBYOBRequest,
           thrown(() => s.getReader({ mode: 'byob' })), thrown(() => s.getReader({ mode: 'other' })), s.locked]",
    );
    assert_eq!(got, r#"[true,"NotSupportedError","undefined","undefined","undefined","TypeError","TypeError",false]"#);
}

#[test]
fn a_stream_is_an_async_iterable() {
    let mut h = page();
    let got = run(
        &mut h,
        "const out = [await all(source(['a', 'b', 'c']))];
         // A `break` cancels the stream, and it releases the reader.
         const log = [];
         const s = source([1, 2, 3], log);
         for await (const v of s) { if (v === 2) break; }
         out.push(log.filter((l) => l.startsWith('cancel')), s.locked, await failure(s.getReader().read().then((r) => { if (!r.done) throw new Error('data'); })));
         // With `preventCancel`, the stream stays.
         const kept = source([1, 2, 3]);
         for await (const v of kept.values({ preventCancel: true })) break;
         out.push(await all(kept));
         // An error of the stream ends the loop.
         const bad = new ReadableStream({ start(c) { c.enqueue(1); }, pull(c) { c.error(new RangeError('x')); } }, { highWaterMark: 0 });
         out.push(await failure(all(bad)), bad.locked);
         const it = source([1]).values();
         out.push(typeof it[Symbol.asyncIterator], it[Symbol.asyncIterator]() === it, await it.return('r'), await it.next(), ReadableStream.prototype[Symbol.asyncIterator] === ReadableStream.prototype.values);
         // `from` takes an iterable and an async iterable.
         out.push(await all(ReadableStream.from([1, Promise.resolve(2), 3])), await all(ReadableStream.from((async function* () { yield 'x'; yield 'y'; })())), thrown(() => ReadableStream.from(5)));
         let ended = 'no';
         const gen = (function* () { try { yield 1; yield 2; } finally { ended = 'yes'; } })();
         const fr = ReadableStream.from(gen).getReader();
         await fr.read();
         await fr.cancel();
         out.push(ended);
         return out",
    );
    assert_eq!(
        got,
        r#"[["a","b","c"],["cancel undefined"],false,"no error",[2,3],"RangeError",false,"function",true,{"value":"r","done":true},{"done":true},true,[1,2,3],["x","y"],"TypeError","yes"]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn a_tee_gives_the_chunks_two_times() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         const s = source([1, 2, 3], log);
         const [a, b] = s.tee();
         const out = [s.locked, await all(a), await all(b)];
         // The source is canceled when the two branches are canceled.
         const log2 = [];
         const [c, d] = source([1, 2, 3], log2).tee();
         const first = c.cancel('one');
         await turns();
         out.push(log2.filter((l) => l.startsWith('cancel')).length);
         await d.cancel('two');
         await first;
         out.push(log2.filter((l) => l.startsWith('cancel')));
         // An error goes to the two branches.
         let ctl;
         const [e, f] = new ReadableStream({ start(x) { ctl = x; } }).tee();
         ctl.error(new RangeError('bad'));
         out.push(await failure(e.getReader().read()), await failure(f.getReader().read()));
         return out",
    );
    assert_eq!(got, r#"[true,[1,2,3],[1,2,3],0,["cancel one,two"],"RangeError","RangeError"]"#);
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn a_writer_writes_in_order_and_feels_the_backpressure() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         let release;
         const ws = new WritableStream({
           write(chunk) { log.push('write ' + chunk); return new Promise((r) => { release = r; }); },
           close() { log.push('close'); },
         }, { highWaterMark: 2 });
         const w = ws.getWriter();
         const out = [ws.locked, w.desiredSize, String(ws), String(w)];
         await w.ready;
         const a = w.write('a');
         out.push(w.desiredSize);
         const b = w.write('b');
         out.push(w.desiredSize);
         let ready = false;
         w.ready.then(() => { ready = true; });
         await turns();
         out.push(ready, log.slice());
         release();
         await a;
         await turns();
         out.push(ready, w.desiredSize, log.slice());
         release();
         await b;
         const closing = w.close();
         out.push(await failure(w.write('c')), await failure(w.close()));
         await closing;
         await w.closed;
         out.push(log.slice(), w.desiredSize, await failure(w.write('d')));
         w.releaseLock();
         out.push(ws.locked, thrown(() => w.desiredSize), await failure(w.ready), await failure(ws.close()));
         return out",
    );
    assert_eq!(
        got,
        r#"[true,2,"[object WritableStream]","[object WritableStreamDefaultWriter]",1,0,false,["write a"],true,1,["write a","write b"],"TypeError","TypeError",["write a","write b","close"],0,"TypeError",false,"TypeError","TypeError","TypeError"]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn an_abort_and_an_error_of_the_sink_end_the_stream() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         let signal;
         const ws = new WritableStream({ start(c) { signal = c.signal; }, write(chunk) { log.push('write ' + chunk); }, abort(reason) { log.push('abort ' + reason); } });
         const w = ws.getWriter();
         await w.ready;
         w.write('a');
         const queued = failure(w.write('b'));
         const out = [signal instanceof AbortSignal, signal.aborted];
         await w.abort('why');
         out.push(signal.aborted, signal.reason, log.slice(), await queued, await failure(w.closed), await failure(w.ready), await failure(w.write('c')), await w.abort('again'));
         // A sink that throws.
         const bad = new WritableStream({ write() { throw new RangeError('sink'); } });
         const bw = bad.getWriter();
         out.push(await failure(bw.write(1)), await failure(bw.closed), await failure(bw.write(2)), bw.desiredSize);
         // An error of the controller.
         let ctl;
         const ew = new WritableStream({ start(c) { ctl = c; } }).getWriter();
         ctl.error(new SyntaxError('ctl'));
         out.push(await failure(ew.write(1)), await failure(ew.closed));
         // An abort of a stream without a writer, and with one. A write before the start of the sink is not written.
         const log3 = [];
         const plain = sink(log3);
         const early = plain.getWriter();
         early.write('early').catch(() => {});
         early.releaseLock();
         out.push(await plain.abort(new EvalError('gone')), await failure(plain.getWriter().write(1)), log3);
         const locked = new WritableStream();
         locked.getWriter();
         out.push(await failure(locked.abort()), await failure(locked.close()), thrown(() => locked.getWriter()));
         return out",
    );
    assert_eq!(
        got,
        r#"[true,false,true,"why",["write a","abort why"],"why","why","why","why",null,"RangeError","RangeError","RangeError",null,"SyntaxError","SyntaxError",null,"EvalError",["abort EvalError: gone"],"TypeError","TypeError","TypeError"]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn a_pipe_moves_the_chunks_and_the_end() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         const s = source(['a', 'b', 'c']);
         const ws = sink(log);
         const done = s.pipeTo(ws);
         const out = [s.locked, ws.locked, await done, log.slice(), s.locked, ws.locked, await failure(ws.getWriter().write('x'))];
         // `preventClose` leaves the destination open.
         const log2 = [];
         const open = sink(log2);
         await source([1]).pipeTo(open, { preventClose: true });
         await source([2]).pipeTo(open);
         out.push(log2);
         // The pipe waits for a slow sink: the source gives one chunk, and the next one after the sink wrote it.
         const pulls = [];
         let release;
         const slow = new WritableStream({ write() { return new Promise((r) => { release = r; }); } }, { highWaterMark: 1 });
         const piping = source([1, 2, 3, 4, 5, 6, 7, 8], pulls, 0).pipeTo(slow);
         await turns();
         out.push(pulls.length);
         for (let i = 0; i < 8; i++) { release(); await turns(); }
         await piping;
         out.push(pulls.length);
         // Arguments that are not valid.
         out.push(await failure(source([]).pipeTo({})), await failure(source([]).pipeTo(new WritableStream(), { signal: 1 })), thrown(() => source([]).pipeThrough({ readable: 1, writable: new WritableStream() })));
         const used = source([]);
         used.getReader();
         out.push(await failure(used.pipeTo(new WritableStream())), thrown(() => used.pipeThrough(new TransformStream())));
         return out",
    );
    assert_eq!(
        got,
        r#"[true,true,null,["write a","write b","write c","close"],false,false,"TypeError",["write 1","write 2","close"],1,9,"TypeError","TypeError","TypeError","TypeError","TypeError"]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn a_pipe_moves_an_error_in_the_two_directions() {
    let mut h = page();
    let got = run(
        &mut h,
        "const out = [];
         // An error of the source aborts the destination.
         let log = [];
         let ctl;
         const bad = new ReadableStream({ start(c) { ctl = c; c.enqueue('a'); } });
         const piping = failure(bad.pipeTo(sink(log)));
         await turns();
         ctl.error(new RangeError('source'));
         out.push(await piping, log.slice());
         // With `preventAbort`, the destination stays.
         log = [];
         const ws = sink(log);
         out.push(await failure(new ReadableStream({ start(c) { c.error(new RangeError('x')); } }).pipeTo(ws, { preventAbort: true })), log.slice(), ws.locked);
         // An error of the destination cancels the source.
         log = [];
         const failing = new WritableStream({ write() { throw new SyntaxError('sink'); } });
         out.push(await failure(source([1, 2, 3], log).pipeTo(failing)), log.filter((l) => l.startsWith('cancel')));
         log = [];
         out.push(await failure(source([1, 2, 3], log).pipeTo(new WritableStream({ write() { throw new SyntaxError('sink'); } }), { preventCancel: true })), log.filter((l) => l.startsWith('cancel')));
         // A destination that is closed.
         const closed = new WritableStream();
         await closed.close();
         log = [];
         out.push(await failure(source([1], log).pipeTo(closed)), log.filter((l) => l.startsWith('cancel')).length);
         // A signal stops the pipe: it aborts the destination and cancels the source.
         log = [];
         const log2 = [];
         const controller = new AbortController();
         const stopped = failure(new ReadableStream({ cancel(r) { log.push('cancel ' + r.name); } }).pipeTo(sink(log2), { signal: controller.signal }));
         await turns();
         controller.abort();
         out.push(await stopped, log, log2.map((l) => l.replace(/:.*/, '')));
         out.push(await failure(source([1]).pipeTo(new WritableStream(), { signal: AbortSignal.abort(new EvalError('early')) })));
         return out",
    );
    assert_eq!(
        got,
        r#"["RangeError",["write a","abort RangeError: source"],"RangeError",[],false,"SyntaxError",["cancel SyntaxError: sink"],"SyntaxError",[],"TypeError",1,"AbortError",["cancel AbortError"],["abort AbortError"],"EvalError"]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn a_transform_stream_changes_the_chunks() {
    let mut h = page();
    let got = run(
        &mut h,
        "const out = [];
         // Without a transformer, the chunks go through.
         out.push(await all(source([1, 2]).pipeThrough(new TransformStream())));
         const upper = () => new TransformStream({
           start(c) { c.enqueue('<'); },
           transform(chunk, c) { c.enqueue(chunk.toUpperCase()); c.enqueue('-'); },
           flush(c) { c.enqueue('>'); },
         });
         out.push((await all(source(['a', 'b']).pipeThrough(upper()))).join(''));
         const t = upper();
         out.push(String(t), t.readable === t.readable, t.readable instanceof ReadableStream, t.writable instanceof WritableStream);
         // An async transform.
         const slow = new TransformStream({ async transform(chunk, c) { await turns(5); c.enqueue(chunk * 2); } });
         out.push(await all(source([1, 2, 3]).pipeThrough(slow)));
         // A chain.
         out.push((await all(source(['x']).pipeThrough(upper()).pipeThrough(upper()))).join(''));
         return out",
    );
    assert_eq!(got, r#"[[1,2],"<A-B->","[object TransformStream]",true,true,true,[2,4,6],"<<-X--->->"]"#);
}

#[test]
fn a_transform_stream_has_backpressure() {
    let mut h = page();
    let got = run(
        &mut h,
        "const log = [];
         const t = new TransformStream({ transform(chunk, c) { log.push('transform ' + chunk); c.enqueue(chunk); } });
         const w = t.writable.getWriter(), r = t.readable.getReader();
         const out = [w.desiredSize];
         w.write(1); w.write(2); w.write(3);
         await turns();
         // No reader took a chunk: no chunk is transformed.
         out.push(log.slice(), w.desiredSize);
         // One read lets one chunk through.
         await r.read();
         await turns();
         out.push(log.slice());
         await r.read();
         await turns();
         out.push(log.slice());
         // A readable side with a mark of 2 takes two chunks before a read.
         const log2 = [];
         const wide = new TransformStream({ transform(chunk, c) { log2.push(chunk); c.enqueue(chunk); } }, undefined, { highWaterMark: 2 });
         const ww = wide.writable.getWriter();
         for (let i = 0; i < 5; i++) ww.write(i);
         await turns();
         out.push(log2);
         return out",
    );
    assert_eq!(got, r#"[1,[],-2,["transform 1"],["transform 1","transform 2"],[0,1]]"#);
}

#[test]
fn a_transform_stream_ends_with_an_error_a_cancel_or_a_terminate() {
    let mut h = page();
    let got = run(
        &mut h,
        "const out = [];
         // The transformer throws: the two sides have the error.
         const bad = new TransformStream({ transform() { throw new RangeError('bad'); } });
         const bw = bad.writable.getWriter(), br = bad.readable.getReader();
         const write = failure(bw.write(1));
         out.push(await failure(br.read()), await write, await failure(bw.closed));
         // `controller.error`.
         let ctl;
         const e = new TransformStream({ start(c) { ctl = c; } });
         ctl.error(new SyntaxError('ctl'));
         out.push(await failure(e.readable.getReader().read()), await failure(e.writable.getWriter().write(1)), thrown(() => ctl.enqueue(1)));
         // `terminate` closes the readable side, and the writable side has an error.
         const term = new TransformStream({ transform(chunk, c) { c.enqueue(chunk); c.terminate(); } });
         const tw = term.writable.getWriter();
         tw.write('a').catch(() => {});
         out.push(await all(term.readable), await failure(tw.write('b')));
         // A cancel of the readable side calls `cancel` of the transformer, and the writable side has the reason.
         const log = [];
         const c = new TransformStream({ cancel(reason) { log.push('cancel ' + reason); }, flush() { log.push('flush'); } });
         await c.readable.cancel('enough');
         out.push(log.slice(), await failure(c.writable.getWriter().write(1)));
         // An abort of the writable side calls it also, and the readable side has the reason.
         const log2 = [];
         const a = new TransformStream({ cancel(reason) { log2.push('cancel ' + reason); } });
         await a.writable.abort('abort');
         out.push(log2, await failure(a.readable.getReader().read()));
         // A flush that fails.
         const f = new TransformStream({ flush() { throw new EvalError('flush'); } });
         const fw = f.writable.getWriter();
         const read = failure(f.readable.getReader().read());
         out.push(await failure(fw.close()), await read);
         // A start that throws.
         out.push(thrown(() => new TransformStream({ start() { throw new RangeError('start'); } })));
         return out",
    );
    assert_eq!(
        got,
        r#"["RangeError","RangeError","RangeError","SyntaxError","SyntaxError","TypeError",["a"],"TypeError",["cancel enough"],"enough",["cancel abort"],"abort","EvalError","EvalError","RangeError"]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn a_blob_and_a_body_are_streams() {
    let mut h = page();
    let got = run(
        &mut h,
        "const out = [];
         const text = (chunks) => new TextDecoder().decode(new Uint8Array(chunks.flatMap((c) => Array.from(c))));
         const blob = new Blob(['hello ', 'world']);
         const chunks = await all(blob.stream());
         out.push(chunks.length, chunks[0] instanceof Uint8Array, text(chunks));
         // A large blob comes in parts of 64 KiB.
         out.push((await all(new Blob([new Uint8Array(200000)]).stream())).map((c) => c.length), (await all(new Blob([]).stream())).length);
         // The body of a response.
         const r = new Response('body text');
         const before = r.bodyUsed;
         const body = r.body;
         out.push(body instanceof ReadableStream, r.body === body, before, r.bodyUsed);
         const reader = body.getReader();
         out.push(text([(await reader.read()).value]), r.bodyUsed, (await reader.read()).done, await failure(r.text()));
         // `text` reads the stream that `body` made.
         const again = new Response('twice');
         again.body;
         out.push(await again.text(), again.bodyUsed, await failure(again.text()));
         // The stream of a body that `text` read is closed.
         const done = new Response('read');
         await done.text();
         out.push((await done.body.getReader().read()).done, done.bodyUsed, thrown(() => new Response(done.body)));
         // A body with a reader cannot be read by the response.
         const held = new Response('held');
         held.body.getReader();
         out.push(held.bodyUsed, await failure(held.text()), thrown(() => held.clone()));
         out.push(new Response().body, new Response(null).body, new Request('/x').body, new Request('/x', { method: 'POST', body: 'q' }).body instanceof ReadableStream);
         return out",
    );
    assert_eq!(got, r#"[1,true,"hello world",[65536,65536,65536,3392],0,true,true,false,false,"body text",true,true,"TypeError","twice",true,"TypeError",true,true,"TypeError",false,"TypeError","TypeError",null,null,null,true]"#);
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn a_response_takes_a_stream_as_its_body() {
    let mut h = page();
    let got = run(
        &mut h,
        "const out = [];
         const enc = (s) => new TextEncoder().encode(s);
         const stream = (parts) => new ReadableStream({ start(c) { for (const p of parts) c.enqueue(p); c.close(); } });
         const r = new Response(stream([enc('{\"a\":'), enc('[1,2]}')]), { headers: { 'Content-Type': 'application/json' } });
         out.push(r.headers.get('content-type'), r.bodyUsed, await r.json(), r.bodyUsed, await failure(r.text()));
         out.push(new Response(stream([])).headers.get('content-type'), await new Response(stream([])).text());
         out.push(new Uint8Array(await new Response(stream([enc('ab'), enc('c')])).arrayBuffer()).length, (await new Response(stream([enc('ab')]), { headers: { 'content-type': 'text/x' } }).blob()).type);
         out.push((await new Response(stream([enc('xyz')])).bytes()).length);
         // The stream is the body.
         const s = stream([enc('same')]);
         const same = new Response(s);
         out.push(same.body === s, s.locked);
         // A clone gets the chunks also.
         const first = new Response(stream([enc('two '), enc('times')]));
         const second = first.clone();
         out.push(await first.text(), await second.text());
         // A chunk that is not a Uint8Array, and a stream with an error.
         out.push(await failure(new Response(stream(['text'])).text()), await failure(new Response(stream([new Uint16Array(1)])).arrayBuffer()));
         out.push(await failure(new Response(new ReadableStream({ start(c) { c.error(new RangeError('x')); } })).text()));
         // A stream that has a reader, or that a script read.
         const locked = stream([]);
         locked.getReader();
         const read = stream([enc('a')]);
         const rr = read.getReader(); await rr.read(); rr.releaseLock();
         out.push(thrown(() => new Response(locked)), thrown(() => new Response(read)), thrown(() => new Response(stream([]), { status: 204 })));
         // The body of a request is not a stream: the page says so.
         out.push(thrown(() => new Request('/x', { method: 'POST', body: stream([]) })), await failure(fetch('/x', { method: 'POST', body: stream([]) })));
         // A stream of the document of a frame is not a body, and it is not text.
         const frame = document.createElement('iframe');
         document.body.append(frame);
         const other = new frame.contentWindow.ReadableStream();
         out.push(thrown(() => new Response(other)), await failure(new Blob(['a']).stream().pipeTo(new frame.contentWindow.WritableStream())), other instanceof ReadableStream);
         return out",
    );
    assert_eq!(
        got,
        r#"["application/json",false,{"a":[1,2]},true,"TypeError",null,"",3,"text/x",3,true,false,"two times","two times","TypeError","TypeError","RangeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError","TypeError",false]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn the_body_of_a_fetch_is_a_stream() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/data"), ScriptedResponse::new(200, "text/plain", &vec![b'x'; 100_000]));
    h.net.respond("GET", &format!("{ORIGIN}/data2"), ScriptedResponse::new(200, "text/plain", b"clone me"));
    let got = run(
        &mut h,
        "const r = await fetch('/data');
         const sizes = [];
         for await (const chunk of r.body) sizes.push(chunk.length);
         const c = await fetch('/data2');
         const copy = c.clone();
         const piped = await new Response(c.body.pipeThrough(new TransformStream())).text();
         return [sizes, r.bodyUsed, await failure(r.text()), piped, await copy.text()]",
    );
    // The chunks of the stream are the parts that the network gave: this network gives the body in one part.
    assert_eq!(got, r#"[[100000],true,"TypeError","clone me","clone me"]"#);
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}

#[test]
fn the_text_streams_encode_and_decode() {
    let mut h = page();
    let got = run(
        &mut h,
        "const out = [];
         const bytes = new TextEncoder().encode('a\u{e9}\u{4e2d}\u{1F600}z');
         // Each byte is a chunk: a character that is split comes whole.
         const one = Array.from(bytes, (b) => Uint8Array.of(b));
         out.push((await all(source(one).pipeThrough(new TextDecoderStream()))).join('|'));
         const d = new TextDecoderStream('utf-8', { fatal: true });
         out.push(d.encoding, d.fatal, d.ignoreBOM, String(d), await failure(all(source([Uint8Array.of(0xFF)]).pipeThrough(d))));
         out.push(await failure(all(source(['text']).pipeThrough(new TextDecoderStream()))), thrown(() => new TextDecoderStream('no-such-encoding')));
         // The end of the input in a character gives U+FFFD.
         out.push((await all(source([Uint8Array.of(0x61, 0xE4)]).pipeThrough(new TextDecoderStream()))).join(''));
         // The encoder joins the two halves of a surrogate pair.
         const e = new TextEncoderStream();
         const encoded = await all(source(['a', '\\uD83D', '\\uDE00', 'b\\uD83D']).pipeThrough(e));
         out.push(e.encoding, String(e), encoded.map((c) => Array.from(c)));
         return out",
    );
    assert_eq!(
        got,
        r#"["a|é|中|😀|z","utf-8",true,false,"[object TextDecoderStream]","TypeError","TypeError","RangeError","a�","utf-8","[object TextEncoderStream]",[[97],[240,159,152,128],[98],[239,191,189]]]"#
    );
    assert_eq!(unhandled(&mut h), Vec::<String>::new());
}
