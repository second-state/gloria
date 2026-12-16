//! The heap limit of a page (docs/browser-design.md, section 9, "The heap limit"): a script that is not trusted
//! cannot make the heap of the documents or the heap of a worker larger than the limit of the host.

mod common;
mod workers;

use gloria::navigate::PageEvent;
use gloria::page::{DEFAULT_HEAP_LIMIT, DEFAULT_WORKER_HEAP_LIMIT};
use workers::{errors, eval, json, page, run, Harness, ORIGIN, WATCH};

const MIB: usize = 1 << 20;
const LIMIT: usize = 32 * MIB;
/// See `SLACK` in `crates/gloria-js/tests/heap_limit.rs`.
const SLACK: usize = 3 * MIB;

/// `GLORIA_GC_STRESS` is set: each safepoint collects. A script that fills a heap of 32 MiB then needs hours,
/// so the tests that fill the heap do nothing (the engine has a test of the limit for this mode).
fn stress() -> bool {
    std::env::var_os("GLORIA_GC_STRESS").is_some()
}

fn limited() -> Harness {
    let mut h = page(&[]);
    h.page.set_heap_limit(LIMIT);
    h
}

/// The number of `PageEvent::OutOfMemory` that the host got.
fn ends(h: &mut Harness) -> usize {
    h.page.take_events().into_iter().filter(|e| matches!(e, PageEvent::OutOfMemory { .. })).count()
}

/// The script ends at the heap limit: the host gets the event, the heap stayed near the limit, and the page
/// runs its next task.
fn runs_out(script: &str) {
    let mut h = limited();
    assert_eq!(h.page.eval(script), Err("the task stopped".to_string()), "{script}");
    assert_eq!(ends(&mut h), 1, "{script}");
    let log = errors(&mut h);
    assert!(log.iter().any(|l| l.contains("more memory than the heap limit of the page")), "{script}: {log:?}");
    let heap = h.page.heap_memory();
    assert!(heap.peak <= LIMIT + SLACK, "{script}: the peak is {}", heap.peak);
    assert_eq!(heap.limit, LIMIT);
    // The page works after the task: a script drops the memory, and a node gets its layout.
    assert_eq!(eval(&mut h, "globalThis.keep = null; document.body.innerHTML = '<p id=p>text</p>'; document.getElementById('p').getBoundingClientRect().width > 0"), "true", "{script}");
    assert_eq!(ends(&mut h), 0, "{script}");
}

#[test]
fn the_defaults_are_a_limit_for_the_page_and_a_limit_for_each_worker() {
    let mut h = page(&[]);
    let heap = h.page.heap_memory();
    assert_eq!((heap.limit, heap.worker_limit), (DEFAULT_HEAP_LIMIT, DEFAULT_WORKER_HEAP_LIMIT));
    assert!(heap.bytes > 0 && heap.bytes <= heap.peak && heap.peak < DEFAULT_HEAP_LIMIT, "{heap:?}");
    assert_eq!((heap.worker_bytes, heap.worker_peak), (0, 0));
    // 0 turns the limit off.
    h.page.set_heap_limit(0);
    assert_eq!(h.page.heap_memory().limit, 0);
    assert_eq!(eval(&mut h, "new ArrayBuffer(600 << 20).byteLength"), (600usize << 20).to_string());
}

#[test]
fn a_buffer_or_a_string_that_does_not_fit_is_a_range_error() {
    if stress() {
        return;
    }
    let mut h = limited();
    let caught = |h: &mut Harness, code: &str| eval(h, &format!("try {{ {code}; 'no error' }} catch (e) {{ e.name + ': ' + e.message }}"));
    assert_eq!(caught(&mut h, "new ArrayBuffer(64 << 20)"), "RangeError: Array buffer allocation failed");
    assert_eq!(caught(&mut h, "new Uint8Array(64 << 20)"), "RangeError: Array buffer allocation failed");
    assert_eq!(caught(&mut h, "'x'.repeat(8 << 20)"), "RangeError: Invalid string length");
    assert_eq!(caught(&mut h, "'x'.padEnd(500000000)"), "RangeError: Invalid string length");
    assert_eq!(caught(&mut h, "new Array(10000000).join('x')"), "RangeError: Invalid string length");
    assert_eq!(caught(&mut h, "globalThis.keep = []; for (;;) keep.push(new ArrayBuffer(4 << 20))"), "RangeError: Array buffer allocation failed");
    assert_eq!(ends(&mut h), 0);
    assert!(h.page.heap_memory().peak <= LIMIT + SLACK, "{:?}", h.page.heap_memory());
}

#[test]
fn a_script_that_fills_the_heap_ends_its_task() {
    if stress() {
        return;
    }
    runs_out("globalThis.keep = []; for (;;) keep.push({ x: 1 });");
    runs_out("globalThis.keep = new Map(); for (let i = 0; ; i++) keep.set(i, [i]);");
    runs_out("globalThis.keep = []; for (;;) keep.push(new Array(1000).fill(0));");
    runs_out("globalThis.keep = []; for (let i = 0; ; i++) keep.push('s' + i);");
    runs_out("globalThis.keep = []; for (;;) keep.push(structuredClone({ a: [1, 2, 3], b: 'text' }));");
    runs_out("globalThis.keep = []; const s = '[' + '[1,2],'.repeat(100000) + '0]'; for (;;) keep.push(JSON.parse(s));");
    runs_out("globalThis.keep = []; try { for (;;) keep.push({ x: 1 }); } catch (e) { keep = 'caught'; } finally { globalThis.ran = true; }");
}

#[test]
fn a_script_cannot_catch_the_end() {
    if stress() {
        return;
    }
    let mut h = limited();
    assert!(h.page.eval("globalThis.keep = []; try { for (;;) keep.push({ x: 1 }); } catch (e) { globalThis.caught = true; } finally { globalThis.ran = true; }").is_err());
    assert_eq!(eval(&mut h, "keep = null; [typeof caught, typeof ran].join()"), "undefined,undefined");
}

#[test]
fn the_nodes_of_the_dom_tree_count() {
    if stress() {
        return;
    }
    let mut h = limited();
    let before = h.page.heap_memory().bytes;
    // The text of a text node and the value of an attribute are host data of the node.
    eval(&mut h, "globalThis.keep = document.createTextNode('x'.repeat(1 << 20)); document.body.setAttribute('data-x', 'y'.repeat(1 << 20)); 0");
    let with = h.page.heap_memory().bytes;
    assert!(with >= before + 2 * MIB, "{before} {with}");
    // A script that makes nodes without end comes to the limit.
    runs_out("globalThis.keep = []; for (;;) keep.push(document.createElement('div'));");
    runs_out("for (;;) document.body.appendChild(document.createElement('p')).textContent = 'some text';");
    runs_out("globalThis.keep = []; for (;;) { const d = document.createElement('div'); d.innerHTML = '<p class=a>x</p>'.repeat(1000); keep.push(d); }");
    // Each element has its own copy of the value of the attribute.
    runs_out("globalThis.keep = []; const v = 'v'.repeat(10000); for (;;) { const d = document.createElement('div'); d.setAttribute('title', v); keep.push(d); }");
}

#[test]
fn a_timer_that_fills_the_heap_ends_each_time() {
    if stress() {
        return;
    }
    let mut h = limited();
    eval(&mut h, "globalThis.keep = []; setInterval(() => { console.log('call'); for (;;) keep.push(new Float64Array(1000)); }, 10); 0");
    for _ in 0..3 {
        h.clock.advance(10.0);
        run(&mut h);
    }
    // The first call fills the heap: a RangeError that the callback does not catch. The page reports the end of
    // each call, and the heap stays below the limit. A later call ends with the RangeError, or at the heap limit
    // before its first statement: the heap is full, and the room that the last array left depends on the bytes
    // of the bindings. Thus the test counts the ends, not the lines of the console log.
    let ends = h.page.take_events().into_iter().filter(|e| matches!(e, PageEvent::ScriptError { .. } | PageEvent::OutOfMemory { .. })).count();
    assert_eq!(ends, 3);
    assert!(h.page.take_log().iter().any(|l| l.text == "call"));
    let heap = h.page.heap_memory();
    assert!(heap.peak <= LIMIT + SLACK, "{heap:?}");
}

#[test]
fn a_navigation_starts_with_an_empty_heap() {
    if stress() {
        return;
    }
    let mut h = limited();
    assert!(h.page.eval("globalThis.keep = []; for (;;) keep.push({ x: 1 });").is_err());
    assert!(h.page.heap_memory().bytes > LIMIT / 2);
    h.page.load_html("<!doctype html><body><p id=p>new</p></body>", &format!("{ORIGIN}/next"));
    h.settle();
    let heap = h.page.heap_memory();
    // The bindings of a document have about 9 MiB; the old document had more than one half of the limit.
    assert!(heap.bytes < LIMIT / 2 && heap.peak < LIMIT / 2, "{heap:?}");
    // The limit stays for the new document.
    assert_eq!(heap.limit, LIMIT);
    assert!(h.page.eval("globalThis.keep = []; for (;;) keep.push({ x: 1 });").is_err());
    assert_eq!(ends(&mut h), 2);
}

#[test]
fn a_frame_uses_the_heap_of_the_page() {
    if stress() {
        return;
    }
    let mut h = limited();
    eval(&mut h, "const f = document.createElement('iframe'); f.srcdoc = '<script>var keep = []; try { for (;;) keep.push({ x: 1 }); } finally { parent.sawFinally = true; }</script>'; document.body.appendChild(f); 0");
    run(&mut h);
    assert_eq!(ends(&mut h), 1);
    assert!(h.page.heap_memory().peak <= LIMIT + SLACK, "{:?}", h.page.heap_memory());
    assert_eq!(eval(&mut h, "typeof sawFinally"), "undefined");
}

#[test]
fn a_worker_has_its_own_limit() {
    if stress() {
        return;
    }
    let mut h = page(&[("/w.js", "var keep = []; onmessage = (e) => { if (e.data === 'fill') { for (;;) keep.push({ x: 1 }); } if (e.data === 'drop') keep = []; postMessage('answer ' + e.data); };")]);
    h.page.set_heap_limit(LIMIT);
    h.page.set_worker_heap_limit(16 * MIB);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage('fill'); 0"));
    // The owner gets an `error` event. The task did not come to its end.
    assert_eq!(json(&mut h, "out"), r#"["error:ErrorEvent|A task of the worker needed more memory than the heap limit of a worker. The page stopped the task.|w.js|0|true"]"#);
    let heap = h.page.heap_memory();
    assert_eq!(heap.worker_limit, 16 * MIB);
    assert!(heap.worker_peak > 15 * MIB && heap.worker_peak <= 16 * MIB + SLACK, "{heap:?}");
    // The heap of the page did not grow, and the page has no event for its own heap.
    assert!(heap.peak < 16 * MIB, "{heap:?}");
    assert_eq!(ends(&mut h), 0);
    // The worker runs its next task.
    eval(&mut h, "out.length = 0; w.postMessage('drop'); 0");
    assert_eq!(json(&mut h, "out"), r#"["message:\"answer drop\""]"#);
    // A limit that the host sets later is the limit of the worker that runs.
    h.page.set_worker_heap_limit(64 * MIB);
    eval(&mut h, "out.length = 0; w.postMessage('fill'); 0");
    let heap = h.page.heap_memory();
    assert!(heap.worker_peak > 60 * MIB && heap.worker_peak <= 64 * MIB + SLACK, "{heap:?}");
}

/// A task of a worker that runs in slices (`Page::set_worker_budget`) ends at the heap limit of the worker. The
/// budget of the steps of such a task is large, so only the heap limit stops it.
#[test]
fn a_task_of_a_worker_in_slices_ends_at_the_limit() {
    if stress() {
        return;
    }
    let mut h = page(&[("/w.js", "var keep = []; onmessage = (e) => { if (e.data === 'fill') { try { for (;;) keep.push({ x: 1 }); } finally { postMessage('finally'); } } if (e.data === 'drop') keep = []; postMessage('answer ' + e.data); };")]);
    h.page.set_worker_heap_limit(16 * MIB);
    h.page.set_step_budget(200_000);
    h.page.set_worker_budget(10_000, 0);
    eval(&mut h, &format!("{WATCH} var ticks = 0; setInterval(() => ticks++, 4); globalThis.w = watch(new Worker('/w.js')); 0"));
    h.page.eval("w.postMessage('fill'); 0").unwrap();
    let mut pumps = 0;
    let mut suspended = 0;
    while h.page.eval("out.length").unwrap() == "0" {
        h.clock.advance(1.0);
        h.page.pump();
        pumps += 1;
        suspended += h.page.has_suspended_task() as usize;
        assert!(pumps < 100_000, "the task did not end");
    }
    // The task was suspended many times before its end, and the timers of the page ran between the slices.
    assert!(suspended > 20, "the task was suspended after {suspended} of {pumps} calls of pump");
    assert!(!h.page.has_suspended_task());
    let ticks: usize = h.page.eval("ticks").unwrap().parse().unwrap();
    assert!(ticks > 5, "{ticks} timer callbacks in {pumps} calls of pump");
    // The owner gets one `error` event, and the `finally` block of the worker did not run.
    assert_eq!(json(&mut h, "out"), r#"["error:ErrorEvent|A task of the worker needed more memory than the heap limit of a worker. The page stopped the task.|w.js|0|true"]"#);
    let heap = h.page.heap_memory();
    assert!(heap.worker_peak > 15 * MIB && heap.worker_peak <= 16 * MIB + SLACK, "{heap:?}");
    assert_eq!(ends(&mut h), 0);
    // The worker runs its next task, in slices too.
    eval(&mut h, "out.length = 0; w.postMessage('drop'); 0");
    assert_eq!(json(&mut h, "out"), r#"["message:\"answer drop\""]"#);
}

/// The owner ends a worker while its task is suspended and its heap is near the limit: the page drops the heap.
#[test]
fn a_worker_that_is_suspended_near_the_limit_goes_away() {
    if stress() {
        return;
    }
    let mut h = page(&[("/w.js", "var keep = []; onmessage = () => { for (;;) keep.push({ x: 1 }); };")]);
    h.page.set_worker_heap_limit(16 * MIB);
    h.page.set_step_budget(200_000);
    h.page.set_worker_budget(50_000, 0);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); 0"));
    h.page.eval("w.postMessage(1); 0").unwrap();
    let mut pumps = 0;
    while h.page.heap_memory().worker_bytes < 8 * MIB {
        h.clock.advance(1.0);
        h.page.pump();
        pumps += 1;
        assert!(pumps < 100_000, "the heap of the worker did not grow");
    }
    assert!(h.page.has_suspended_task());
    eval(&mut h, "w.terminate(); 0");
    assert!(!h.page.has_suspended_task());
    let heap = h.page.heap_memory();
    assert_eq!(heap.worker_bytes, 0, "{heap:?}");
    assert_eq!(json(&mut h, "out"), "[]");
    assert_eq!(ends(&mut h), 0);
}
