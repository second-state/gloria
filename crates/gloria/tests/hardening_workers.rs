//! Workers, message ports, Blob objects, the structured clone, streams, compression, and the limits of a page:
//! the attack tests of a security review. Each test states the safe behavior.
//!
//! A test with the comment `DEFECT` failed before the fix: the comment has the attack, the severity, and the root cause.
//! A test without that comment is an attack that the code resists.
//!
//! The review looked for defects that a mechanism against changed built-in objects does not repair: memory of
//! Rust that a script fills and that no limit counts, work of a native function that the step budget does not
//! count, and a task in slices that stops in the middle of a sequence of the bindings.
//!
//! The tests of memory read the counts of the page (`Page::stream_memory`, `Page::memory_peaks`,
//! `Page::heap_memory`) and the capacity of the text that the page gives to the host.

mod common;
mod workers;

use common::Harness;
use gloria::host::Clock;
use gloria::navigate::PageEvent;
use std::time::{Duration, Instant};
use workers::{errors, json, run};

const MIB: usize = 1 << 20;

/// The heap limit of the pages of the memory tests.
const HEAP: usize = 64 << 20;

/// Runs a script of the page. The result is the value as text, or the text of the error.
fn ev(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| format!("error: {e}"))
}

/// Pumps the page `count` times. The clock moves, so the timers run.
fn pumps(h: &mut Harness, count: usize) {
    for _ in 0..count {
        h.clock.advance(20.0);
        h.page.pump();
    }
}

/// Pumps the page until no task of a worker is suspended and no timer is due.
fn rest(h: &mut Harness) {
    for _ in 0..20000 {
        h.clock.advance(1.0);
        let pump = h.page.pump();
        if !h.page.has_suspended_task() && !pump.loading && pump.next_timer.is_none_or(|t| t > h.clock.now()) {
            break;
        }
    }
    pumps(h, 20);
}

/// A page with a small heap limit, for the tests of memory.
fn small_page() -> Harness {
    let mut h = workers::page(&[]);
    h.page.set_heap_limit(HEAP);
    h
}

/// The time of a script of the page.
fn timed(h: &mut Harness, code: &str) -> Duration {
    let start = Instant::now();
    let out = ev(h, code);
    run(h);
    assert!(!out.starts_with("error"), "{code}: {out}");
    start.elapsed()
}

/// Fails if the time of a script grows more than linearly: `large` has 4 times the input of `small`. A linear
/// function gives a ratio of 4, and a quadratic function gives 16. Each time is the smallest of three runs
/// (`common::smallest_times`).
fn assert_linear(what: &str, h: &mut Harness, small: &str, large: &str) {
    let (small, large) = common::smallest_times(small, large, |code| timed(h, code));
    // With `GLORIA_GC_STRESS`, each safepoint collects, and a collection reads each object of the script: the
    // time of each script then grows with the square of its objects, and it tells nothing about the function.
    if std::env::var_os("GLORIA_GC_STRESS").is_some() {
        return;
    }
    let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-6);
    assert!(large < small * 8 + Duration::from_millis(10), "{what}: 4 times the input needs {ratio:.1} times the time ({small:?} and {large:?})");
}

// ---- Memory of Rust that a script fills ----

/// DEFECT. Severity: high.
///
/// The attack: a script gives each of many `DecompressionStream` objects one large chunk of valid compressed
/// data, and it reads one chunk from each. The decompressor copies the full chunk into its input
/// (`Decompressor::push`) and makes data only when the reader wants it, so the copy stays. The page counts
/// 200 KiB for a decompressor, whatever its input holds. 80 streams with 4 MiB each hold 320 MiB of Rust memory
/// in a page whose heap limit is 64 MiB, and the limit of 64 MiB for the states of the streams does not see
/// them. With the default limits, 327 streams can each hold a chunk as large as the heap permits.
///
/// The root cause: `crates/gloria/src/js/compression.rs:128` (`decompress_push`) gives the bytes to
/// `crates/gloria/src/deflate.rs:901` (`Decompressor::push`) without a limit and without a `budget::Charge`.
/// `Codec::cost` (`compression.rs:37`) is a constant.
#[test]
fn the_input_of_a_decompression_stream_counts_in_a_limit() {
    let mut h = small_page();
    // A raw DEFLATE stream of stored blocks: 5 bytes of header and 65535 bytes of data in each block.
    ev(
        &mut h,
        "const size = 65540 * 64; globalThis.data = new Uint8Array(size);
         for (let at = 0; at < size; at += 65540) { data[at + 1] = 255; data[at + 2] = 255; }
         globalThis.keep = []; globalThis.reads = 0; globalThis.refused = 0;
         globalThis.timer = setInterval(() => {
           const d = new DecompressionStream('deflate-raw');
           const w = d.writable.getWriter();
           w.write(data).catch((e) => { if (e instanceof RangeError) refused++; });
           d.readable.getReader().read().then(() => { reads++; }, () => {});
           keep.push(d, w);
           if (keep.length === 160) clearInterval(timer);
         }, 0); 0",
    );
    // The count of the page has the input that waits in each decompressor: it grows above the constant of the
    // 80 states, and it stays in the limit of 64 MiB. The stream refuses the chunks that do not fit.
    let mut most = 0;
    for _ in 0..100 {
        pumps(&mut h, 1);
        most = most.max(h.page.stream_memory());
    }
    assert_eq!(ev(&mut h, "keep.length"), "160");
    assert!(most > 32 * MIB, "the count of the stream states has no input: {most} bytes for 80 streams with 4 MiB each");
    assert!(most <= 64 * MIB, "the streams hold {most} bytes; the limit of the stream states is 64 MiB");
    assert_ne!(ev(&mut h, "refused"), "0", "no write was refused");
}

/// DEFECT. Severity: high.
///
/// The attack: a script writes long lines to the console. Each line is a `String` of Rust in `Core::log`, and
/// the list has no limit. The host can take the lines only between two calls of `pump`; one task can write
/// millions of lines. 20 timer tasks with 16 lines of 1 MiB hold 320 MiB in a page whose heap limit is 64 MiB.
/// A worker writes to the same list.
///
/// The root cause: `crates/gloria/src/page.rs:1700` (`Core::log_at`) and `page.rs:1678` (`Core::log`) push to a
/// `Vec` without a limit; `crates/gloria/src/js/window.rs:104` (`$.log`) copies the text of the script.
#[test]
fn the_console_log_has_a_limit() {
    let mut h = small_page();
    ev(&mut h, "globalThis.line = 'x'.repeat(1 << 20); globalThis.tasks = 0; globalThis.timer = setInterval(() => { for (let i = 0; i < 16; i++) console.log(line); if (++tasks === 20) clearInterval(timer); }, 0); 0");
    pumps(&mut h, 30);
    assert_eq!(ev(&mut h, "tasks"), "20");
    // The buffers of the lines that wait for the host: 320 lines of 1 MiB came.
    let log = h.page.take_log();
    let held: usize = log.iter().map(|l| l.text.capacity()).sum();
    assert!(held <= gloria::page::LOG_BYTES + gloria::page::LOG_LINE_BYTES + 1024, "the console log holds {held} bytes in {} lines", log.len());
    assert!(log.iter().all(|l| l.text.len() <= gloria::page::LOG_LINE_BYTES + 64));
}

/// DEFECT. Severity: high.
///
/// The attack: the same as the test before, with `reportError`. One call makes three copies of the message
/// in Rust: the line of the console log, the record in `Core::script_errors`, and the `PageEvent::ScriptError`
/// for the host. 10 tasks with 16 errors of 1 MiB hold approximately 480 MiB.
///
/// The root cause: `crates/gloria/src/js/globals.rs:12` (`$.scriptError`) and `crates/gloria/src/page.rs:1684`
/// (`Core::script_error`) keep each message without a limit.
#[test]
fn the_script_errors_that_wait_for_the_host_have_a_limit() {
    let mut h = small_page();
    ev(&mut h, "globalThis.text = 'x'.repeat(1 << 20); globalThis.tasks = 0; globalThis.timer = setInterval(() => { for (let i = 0; i < 16; i++) reportError(text); if (++tasks === 10) clearInterval(timer); }, 0); 0");
    pumps(&mut h, 20);
    assert_eq!(ev(&mut h, "tasks"), "10");
    // The buffers of the events and of the lines that wait for the host: 160 errors of 1 MiB came.
    let mut held = 0;
    let mut count = 0;
    for event in h.page.take_events() {
        if let PageEvent::ScriptError { message, url, stack, .. } = event {
            count += 1;
            held += message.capacity() + url.capacity() + stack.map_or(0, |s| s.capacity());
        }
    }
    held += h.page.take_log().iter().map(|l| l.text.capacity()).sum::<usize>();
    assert_eq!(count, 160);
    assert!(held < 32 * MIB, "the script errors that wait hold {held} bytes");
}

/// DEFECT. Severity: medium.
///
/// The attack: `new Worker(url, { name })` copies the name into the record of the worker in Rust. The name has
/// no limit and no `budget::Charge`. `terminate()` marks the record as dead, and the page removes dead records
/// only in the next `pump`. Thus a loop of the constructor and `terminate()` in one task holds one copy of the
/// name for each turn: 60 turns with a name of 4 MiB hold 240 MiB in a page whose heap limit is 64 MiB. The
/// limit of 8 workers does not stop the loop, because a dead record does not count. The names of the workers
/// that live (8 by default) stay as long as the workers live.
///
/// The root cause: `crates/gloria/src/js/worker.rs:118` (`worker_create`) and
/// `crates/gloria/src/worker.rs:283` (`Hub::create`) keep `name`; `worker.rs:375` (`Hub::kill`) keeps the
/// record with its name until `Page::remove_dead_workers` (`worker.rs:762`).
#[test]
fn the_names_of_workers_count_in_a_limit() {
    let mut h = small_page();
    let out = ev(&mut h, "{ const name = 'x'.repeat(4 << 20); for (let i = 0; i < 60; i++) new Worker('/never.js', { name }).terminate(); 'done' }");
    assert_eq!(out, "done");
    // The name counts in the budget of the messages while the worker lives, and `terminate()` gives it back:
    // the peak has one name, not 60.
    let (peak, _) = h.page.memory_peaks();
    assert!(peak >= 4 * MIB, "the name of a worker does not count: the peak is {peak} bytes");
    assert!(peak < 16 * MIB, "60 workers that ended hold {peak} bytes of names in one task");
    assert_eq!(h.page.message_memory(), 0);
    // A worker that lives keeps its name in the count.
    ev(&mut h, "globalThis.kept = new Worker('/never.js', { name: 'y'.repeat(4 << 20) }); 0");
    assert!(h.page.message_memory() >= 4 * MIB);
}

// ---- Work that the step budget does not count ----

/// DEFECT. Severity: medium.
///
/// The attack: `response.formData()` with a `multipart/form-data` body whose boundary is long and has the
/// form of the body. The search for the boundary compares the full boundary at each position of the body, so
/// the time is the size of the body times the size of the boundary. The call is one native function that
/// counts no steps: a body of 8 MiB with a boundary of 4 MiB keeps the thread of the page for many minutes,
/// and the step budget of the task does not stop it. A debug build needs 0.13 s for 128 KiB and 1.8 s for
/// 512 KiB.
///
/// The root cause: `crates/gloria/src/js/net.rs:490` (`find`) is a naive search, and
/// `net.rs:549` (`multipart_decode`) does not call `Vm::tick`.
#[test]
fn the_time_of_form_data_is_linear_in_the_size_of_the_body() {
    let mut h = workers::page(&[]);
    let read = |n: usize| {
        format!(
            "{{ const n = {n}; new Response('-'.repeat(2 * n), {{ headers: {{ 'content-type': 'multipart/form-data; boundary=' + '-'.repeat(n - 2) + 'b' }} }}).formData().catch(() => 0); 0 }}"
        )
    };
    assert_linear("formData() of a body with a long boundary", &mut h, &read(65536), &read(262144));
}

/// DEFECT. Severity: medium.
///
/// The attack: a script makes many timers and clears each one. `$.clearTimer` reads the full list of the
/// timers for each call, and the call is one step of the task. 20 000 timers need 2.5 s in a debug build, and
/// the time grows with the square of the number: the step budget of 200 000 000 steps permits millions of
/// timers, so one task keeps the thread of the page for hours.
///
/// The root cause: `crates/gloria/src/js/window.rs:84` (`clear_timer`) calls `retain` on the `Vec` of all
/// timers, and no limit bounds the number of the timers (`window.rs:67`, `set_timer`).
#[test]
fn the_time_of_clear_timeout_does_not_grow_with_the_number_of_timers() {
    let mut h = workers::page(&[]);
    let clear = |n: usize| format!("{{ const ids = []; for (let i = 0; i < {n}; i++) ids.push(setTimeout(() => 0, 1e9)); for (const id of ids) clearTimeout(id); 0 }}");
    assert_linear("clearTimeout of each timer", &mut h, &clear(5000), &clear(20000));
}

/// DEFECT. Severity: medium.
///
/// The attack: a loop that gives a large buffer to `crypto.subtle.digest`. The hash of the buffer is one step
/// of the task, whatever the size of the buffer. A task with the default budget can hash a buffer of 64 MiB
/// millions of times; the step budget does not end the task. The compression streams and the canvas count
/// their work as steps (`Vm::tick`); this function does not.
///
/// The root cause: `crates/gloria/src/js/globals.rs:120` (`digest`) does not call `Vm::tick`. The same is true
/// for the other native functions of `WORKER_INTERNAL` whose work grows with their input: `$.textDecode`,
/// `$.utf8Encode`, `$.btoa`, `$.atob`, `$.formDecode`, `$.formEncode`, `$.multipartEncode`, `$.multipartDecode`,
/// `$.dataUrl`, `$.blob('create')`, and the copy of the buffers of a message (`js/worker.rs:19`).
#[test]
fn the_work_of_a_digest_counts_as_steps() {
    let mut h = workers::page(&[]);
    h.page.set_step_budget(10_000);
    // 16 MiB of data for a budget of 10 000 steps.
    ev(&mut h, "{ const b = new ArrayBuffer(1 << 20); for (let i = 0; i < 16; i++) crypto.subtle.digest('SHA-256', b); 0 }");
    assert!(errors(&mut h).iter().any(|l| l.contains("more steps than the budget")), "the task hashed 16 MiB with a budget of 10 000 steps");
}

/// DEFECT. Severity: medium. The same root cause as the test before, for `TextDecoder`
/// (`crates/gloria/src/js/net.rs:322`, `text_decode`).
#[test]
fn the_work_of_a_text_decoder_counts_as_steps() {
    let mut h = workers::page(&[]);
    h.page.set_step_budget(10_000);
    ev(&mut h, "{ const b = new Uint8Array(1 << 20); const d = new TextDecoder(); for (let i = 0; i < 16; i++) d.decode(b); 0 }");
    assert!(errors(&mut h).iter().any(|l| l.contains("more steps than the budget")), "the task decoded 16 MiB with a budget of 10 000 steps");
}

// ---- A task in slices ----

/// DEFECT. Severity: low (a message port is lost without an error; no data goes to another global scope).
///
/// The attack: no attack is necessary. A worker sends message ports to its owner in a long task of a `message`
/// event. The bindings move a port in three native calls: `$.portPipe` makes the pipe, `$.portLeave` gives the
/// end to the page, and `$.workerSend` sends the message. The task can suspend between the calls, because the
/// bindings are JavaScript. In that time the new end has no home and is in no message, so the next `pump`
/// closes it as lost (`Hub::sweep_ends`). The owner then gets a port object that is dead: its messages go
/// nowhere, and no script gets an error. With a slice of 97 steps, 20 of 60 ports are dead; with 1000 steps, 5.
/// The default slice of 1 000 000 steps has the same window.
///
/// The root cause: `crates/gloria/src/worker.rs:460` (`sweep_ends`, called from `run_workers` at
/// `worker.rs:714`) does not know that the global scope of `End::sender` is in a suspended task, and
/// `S.ports.out` (`crates/gloria/src/js/globals.js:224`) is not one step for the page.
#[test]
fn a_port_that_a_worker_sends_in_a_long_task_arrives() {
    let script = "onmessage = () => { for (let i = 0; i < 60; i++) { const c = new MessageChannel(); c.port2.onmessage = (m) => m.target.postMessage('echo'); postMessage(i, [c.port1]); } };";
    for slice in [0u64, 1000, 97] {
        let mut h = workers::page(&[("/w.js", script)]);
        h.page.set_worker_budget(slice, 0);
        ev(&mut h, "globalThis.got = 0; globalThis.echoes = 0; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => { got++; const p = e.ports[0]; p.onmessage = () => echoes++; p.postMessage('ping'); }; w.postMessage(0); 0");
        rest(&mut h);
        assert_eq!(ev(&mut h, "got"), "60", "a slice of {slice} steps");
        assert_eq!(ev(&mut h, "echoes"), "60", "a slice of {slice} steps: each port that the owner got must answer");
    }
}

/// A listener object whose `handleEvent` is a getter gives a new function for each event. The page calls the
/// function from the host side in slices, and the function is in no list of the page: the collector must not
/// free it. Run the test with `GLORIA_GC_STRESS=1` also.
#[test]
fn a_listener_from_a_getter_runs_in_slices() {
    let script = "let n = 0; addEventListener('message', { get handleEvent() { const tag = 'tag' + (++n); return function (e) { let s = 0; for (let i = 0; i < 3000; i++) s += i; postMessage(tag + ':' + s + ':' + e.data); }; } });";
    let mut h = workers::page(&[("/w.js", script)]);
    h.page.set_worker_budget(50, 0);
    ev(&mut h, "globalThis.got = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => got.push(e.data); w.postMessage('a'); w.postMessage('b'); 0");
    rest(&mut h);
    assert_eq!(json(&mut h, "got"), r#"["tag1:4498500:a","tag2:4498500:b"]"#);
}

// ---- The structured clone ----

/// A script controls the tag of an object (`Symbol.toStringTag`) and the properties that `serialize` reads
/// from it. The records that it makes in this way give the receiver no object of a type outside the lists,
/// and no property of a prototype.
#[test]
fn a_forged_tag_makes_no_object_outside_the_lists() {
    let mut h = workers::page(&[]);
    let tries = [
        // The name of an error that is a property of `Object.prototype`, not a name of the list.
        ("structuredClone({ [Symbol.toStringTag]: 'Error', name: 'toString', message: 'm' })", "TypeError"),
        ("structuredClone({ [Symbol.toStringTag]: 'Error', name: '__proto__', message: 'm' })", "TypeError"),
        ("structuredClone({ [Symbol.toStringTag]: 'Error', name: 'constructor', message: 'm' })", "TypeError"),
        // A length that is not a length.
        ("structuredClone({ [Symbol.toStringTag]: 'Array', length: -1 })", "RangeError"),
        ("structuredClone({ [Symbol.toStringTag]: 'Array', length: 2 ** 32 })", "RangeError"),
    ];
    for (code, name) in tries {
        let out = ev(&mut h, code);
        assert!(out.starts_with(&format!("error: {name}")), "{code}: {out}");
    }
    // A view with an own `length`, `byteOffset`, or `buffer`: `serialize` reads the view with the getters of the
    // start, so the copy has the bytes of the view.
    for member in ["length', { value: 1e9 }", "byteOffset', { value: 1e9 }", "buffer', { value: [1, 2, 3] }"] {
        let code = format!("{{ const u = new Uint8Array([1, 2, 3, 4]).subarray(1); Object.defineProperty(u, '{member}); const c = structuredClone(u); c.constructor.name + ' ' + c.join() }}");
        assert_eq!(ev(&mut h, &code), "Uint8Array 2,3,4", "{code}");
    }
    // A key that sets a prototype in an assignment is an own property of the copy.
    assert_eq!(ev(&mut h, "{ const o = JSON.parse('{\"__proto__\": {\"polluted\": 1}}'); const c = structuredClone(o); [Object.getPrototypeOf(c) === Object.prototype, Object.hasOwn(c, '__proto__'), ({}).polluted].join() }"), "true,true,");
}

/// An array with the largest length and one element goes to a worker and back. No side makes a list with one
/// place for each index.
#[test]
fn a_sparse_array_with_the_largest_length_makes_no_large_list() {
    let mut h = workers::page(&[("/echo.js", "onmessage = (e) => postMessage(e.data);")]);
    ev(&mut h, "globalThis.back = null; globalThis.w = new Worker('/echo.js'); w.onmessage = (e) => { back = e.data; }; 0");
    run(&mut h);
    let before = h.page.heap_memory();
    let start = Instant::now();
    ev(&mut h, "{ const a = []; a[4294967294] = 'last'; w.postMessage(a); 0 }");
    run(&mut h);
    assert_eq!(ev(&mut h, "[back.length, back[4294967294], Object.keys(back).length].join()"), "4294967295,last,1");
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    // A list with one place for each index has 32 GiB: the heaps and the messages stayed small.
    let after = h.page.heap_memory();
    assert!(after.peak < before.peak + 16 * MIB && after.worker_peak < before.worker_peak + 16 * MIB, "{before:?} {after:?}");
    assert!(h.page.memory_peaks().0 < 16 * MIB);
}

// ---- The internal functions ----

/// The bindings call functions of the page: a timer callback, a microtask, the functions of an underlying
/// source, the `size` function of a strategy, a listener, and a `then` function. No such function gets the
/// function of the bindings that called it (`caller`), so it cannot reach a closure with the internal functions.
#[test]
fn a_callback_does_not_get_the_function_of_the_bindings_that_called_it() {
    let mut h = workers::page(&[]);
    ev(
        &mut h,
        "globalThis.seen = [];
         globalThis.probe = function () {
           for (const read of [() => probe.caller, () => arguments.callee.caller]) {
             try { const c = read(); seen.push(c === null ? 'null' : typeof c); } catch (e) { seen.push('throws'); }
           }
           return 1;
         };
         setTimeout(probe, 0); queueMicrotask(probe);
         new ReadableStream({ start: probe, pull: probe }, { size: probe });
         new WritableStream({ start: probe, write: probe }).getWriter().write(1);
         new TransformStream({ start: probe, transform: probe });
         addEventListener('probe', probe); dispatchEvent(new Event('probe'));
         Promise.resolve({ then: probe });
         new Response(new ReadableStream({ pull: probe })).text().catch(() => 0);
         const c = new MessageChannel(); c.port2.onmessage = probe; c.port1.postMessage(0); 0",
    );
    pumps(&mut h, 5);
    let seen = json(&mut h, "seen");
    assert!(seen.len() > 20, "{seen}");
    assert!(!seen.contains("function") && !seen.contains("object"), "{seen}");
}

/// A port whose messages have ports, 300 levels deep, goes to a worker. The bindings move the ports with a
/// recursive function. The call ends with an error or it sends the port; in the two cases the page keeps no
/// pipe that no script can reach, and no message stays in the budget.
#[test]
fn a_deep_chain_of_ports_in_ports_leaves_nothing() {
    let mut h = workers::page(&[("/idle.js", "onmessage = (e) => { for (const p of e.ports) p.close(); };")]);
    ev(&mut h, "globalThis.w = new Worker('/idle.js'); 0");
    run(&mut h);
    let out = ev(
        &mut h,
        "{ let p = new MessageChannel().port1;
           for (let i = 0; i < 300; i++) { const d = new MessageChannel(); d.port1.postMessage(0, [p]); p = d.port2; }
           try { w.postMessage(0, [p]); 'sent' } catch (e) { e.name } }",
    );
    assert!(out == "sent" || out == "RangeError" || out == "DataCloneError", "{out}");
    rest(&mut h);
    assert_eq!(h.page.message_memory(), 0);
    assert_eq!(h.page.worker_stats().port_ends, 0);
    // The page and the worker work.
    assert_eq!(ev(&mut h, "1 + 1"), "2");
}
