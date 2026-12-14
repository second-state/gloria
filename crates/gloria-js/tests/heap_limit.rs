//! The heap limit (docs/js-engine-design.md, section 2b): a script that is not trusted cannot make the heap
//! larger than the limit. An allocation of a size that the script gives throws a RangeError. Each other
//! allocation ends the call with an error that the script cannot catch.

use gloria_js::{Engine, EngineError, RunState};

const MIB: usize = 1 << 20;
const LIMIT: usize = 32 * MIB;
/// The count can pass the limit by the amount that a script allocates between two collections of a full heap
/// (1 MiB here), and by one step of a block that grows. See "The slack" in the design.
const SLACK: usize = 3 * MIB;

/// `GLORIA_GC_STRESS` is set: each safepoint collects. A script that fills a heap of 32 MiB then needs hours,
/// so the tests that fill the heap do nothing. `the_limit_holds_in_the_stress_mode_of_the_collector` is the
/// test of the limit for this mode: it has a small limit.
fn stress() -> bool {
    std::env::var_os("GLORIA_GC_STRESS").is_some()
}

fn engine() -> Engine {
    let mut e = Engine::new();
    e.set_heap_limit(LIMIT);
    // A test that does not stop at the heap limit must stop.
    e.set_step_limit(3_000_000_000);
    e
}

/// The script ends with `EngineError::OutOfMemory`, the heap stayed near the limit, and the engine works after it.
fn runs_out(script: &str) {
    runs_out_within(script, SLACK);
}

/// The same for a script that makes a large hash table: the table of a Map, a Set, or an object with many
/// properties grows to twice its size in one step.
fn runs_out_with_table(script: &str) {
    runs_out_within(script, LIMIT / 4);
}

fn runs_out_within(script: &str, slack: usize) {
    let mut e = engine();
    let r = e.eval_script(script);
    assert!(matches!(r, Err(EngineError::OutOfMemory)), "{script}: {r:?}");
    assert!(e.heap_bytes_peak() <= LIMIT + slack, "{script}: the peak is {}", e.heap_bytes_peak());
    works_after(&mut e, script);
}

/// The script makes property names without end. The engine does not collect a property name
/// (docs/js-engine-design.md, section 7). Thus the heap stays large after the script.
fn runs_out_of_names(script: &str) {
    let mut e = engine();
    let r = e.eval_script(script);
    assert!(matches!(r, Err(EngineError::OutOfMemory)), "{script}: {r:?}");
    assert!(e.heap_bytes_peak() <= LIMIT + SLACK, "{script}: the peak is {}", e.heap_bytes_peak());
    assert_eq!(e.eval_script("o = null; 1 + 1").unwrap(), "2");
}

fn works_after(e: &mut Engine, script: &str) {
    // The globals of the script are live. A new script drops them, and the heap is small again.
    // The heap is full until the script drops them: the script must not need memory before that.
    e.eval_script("var a, b, f, g, it, k, keep, m, o, p, r, s, t, w; a = b = f = g = it = k = keep = m = o = p = r = s = t = w = undefined; 0").unwrap();
    e.gc();
    assert!(e.heap_bytes() < 4 * MIB, "{script}: the heap holds {} bytes after the error", e.heap_bytes());
    assert_eq!(e.eval_script("var a = []; for (var i = 0; i < 1000; i++) a.push({ i: i }); a.length + [1, 2, 3].map(function (x) { return x * 2; }).join('')").unwrap(), "1000246");
}

/// The script gets a RangeError with `message`, and it can continue.
fn range_error(script: &str, message: &str) {
    let mut e = engine();
    let r = e.eval_script(&format!("var caught = 'no error'; try {{ {script} }} catch (err) {{ caught = err.name + ': ' + err.message; }} caught"));
    assert_eq!(r.as_deref().map_err(|e| e.to_string()), Ok(format!("RangeError: {message}").as_str()), "{script}");
    assert!(e.heap_bytes_peak() <= LIMIT + SLACK, "{script}: the peak is {}", e.heap_bytes_peak());
    works_after(&mut e, script);
}

#[test]
fn a_buffer_that_does_not_fit_is_a_range_error() {
    if stress() {
        return;
    }
    range_error("new ArrayBuffer(64 << 20)", "Array buffer allocation failed");
    range_error("new Uint8Array(64 << 20)", "Array buffer allocation failed");
    range_error("new Float64Array(8 << 20)", "Array buffer allocation failed");
    range_error("new SharedArrayBuffer(64 << 20)", "Array buffer allocation failed");
    range_error("var keep = []; for (;;) keep.push(new ArrayBuffer(4 << 20));", "Array buffer allocation failed");
    range_error("var keep = []; for (;;) keep.push(new Uint8Array(1 << 20));", "Array buffer allocation failed");
    range_error("var b = new ArrayBuffer(16, { maxByteLength: 1 << 30 }); b.resize(64 << 20);", "Array buffer allocation failed");
    range_error("var b = new SharedArrayBuffer(16, { maxByteLength: 1 << 30 }); b.grow(64 << 20);", "Array buffer allocation failed");
    range_error("new ArrayBuffer(16).transfer(64 << 20)", "Array buffer allocation failed");
    range_error("var keep = []; for (;;) keep.push(new Uint8Array(3 << 20).slice());", "Array buffer allocation failed");
}

#[test]
fn a_string_that_does_not_fit_is_a_range_error() {
    if stress() {
        return;
    }
    // With a limit, a string holds at most one eighth of the limit: 2 MiB of code units here.
    range_error("'x'.repeat(3 << 20)", "Invalid string length");
    range_error("'x'.padEnd(3 << 20)", "Invalid string length");
    range_error("'x'.padStart(500000000, 'ab')", "Invalid string length");
    range_error("var s = 'x'.repeat(1 << 20); s = s + s + s;", "Invalid string length");
    range_error("var s = 'x'; for (;;) s += s;", "Invalid string length");
    range_error("new Array(3 << 20).join('x')", "Invalid string length");
    range_error("new Array(4000000000).join('x')", "Invalid string length");
    range_error("var s = 'x'.repeat(1 << 20); [s, s, s, s].join('')", "Invalid string length");
    range_error("var s = 'x'.repeat(1 << 20); [s, s, s, s].toString()", "Invalid string length");
    range_error("var s = 'x'.repeat(1 << 20); JSON.stringify([s, s, s, s])", "Invalid string length");
    range_error("var s = 'x'.repeat(1 << 20); s.replaceAll('x', 'yyyy')", "Invalid string length");
    range_error("var s = 'x'.repeat(1 << 20); s.replace(/x{1024}/g, 'y'.repeat(4096))", "Invalid string length");
    range_error("var s = 'x'.repeat(1 << 20); s.concat(s, s, s)", "Invalid string length");
    range_error("var s = 'x'.repeat(1 << 20); `${s}${s}${s}`", "Invalid string length");
    range_error("var keep = []; for (;;) keep.push('x'.repeat(1 << 20) + 'y'.repeat(1 << 19));", "Invalid string length");
    range_error("String.fromCharCode.apply(null, new Array(100000)).repeat(100)", "Invalid string length");
    range_error("new Uint8Array(1 << 20).join('xx')", "Invalid string length");
    // Each string is a rope of the string before it. The concatenation that does not fit is the error.
    range_error("var s = ''; var a = []; for (var i = 0; ; i++) { s += 'ab'; a.push(s); }", "Invalid string length");
}

#[test]
fn memory_that_grows_in_small_steps_ends_the_call() {
    if stress() {
        return;
    }
    runs_out("var a = []; for (;;) a.push(1);");
    runs_out("var a = []; for (var i = 0; ; i++) a[i] = i;");
    runs_out("var a = []; for (;;) a.push({ x: 1 });");
    runs_out("var a = []; for (;;) a.push([1, 2, 3]);");
    runs_out_of_names("var o = {}; for (var i = 0; ; i++) o['k' + i] = i;");
    runs_out("var o = {}; for (var i = 0; ; i++) o[i * 3] = i;");
    runs_out("var m = new Map(); for (var i = 0; ; i++) m.set(i, i);");
    runs_out("var m = new Map(); for (var i = 0; ; i++) m.set('k' + i, { i: i });");
    runs_out("var s = new Set(); for (var i = 0; ; i++) s.add(i);");
    runs_out("var a = []; for (var i = 0; ; i++) a.push('s' + i);");
    runs_out("var a = []; for (var i = 0; ; i++) a.push(function () { return i; });");
    runs_out("var a = []; for (var i = 1n; ; i *= 3n) a.push(i * i);");
    runs_out("var a = []; for (var i = 0; ; i++) a.push(Symbol(i));");
    runs_out("var a = []; for (var i = 0; ; i++) a.push(new RegExp('a{1,3}b' + i));");
    runs_out("var a = []; for (var i = 0; ; i++) a.push(new Function('return ' + i + ' + ' + 'x'.repeat(100) + ';'));");
    runs_out("var a = []; for (var i = 0; ; i++) a.push(eval('(function () { return ' + i + '; })'));");
    runs_out("function* g() { var a = 1; yield a; yield a; } var a = []; for (;;) { var it = g(); it.next(); a.push(it); }");
    runs_out("var p = new Promise(function () {}); for (;;) p.then(function () {});");
    runs_out("var a = []; for (;;) a.push(new Error('e'));");
    runs_out("var a = []; for (;;) a.push(new Date());");
    runs_out("var w = new WeakMap(); var a = []; for (;;) { var k = {}; a.push(k); w.set(k, [k]); }");
    runs_out("var r = new FinalizationRegistry(function () {}); var t = {}; for (;;) r.register(t, 1);");
    runs_out("var o = {}; for (;;) o = { next: o };");
}

#[test]
fn a_native_function_with_a_long_loop_ends_the_call() {
    if stress() {
        return;
    }
    // One call of a native function makes all the memory. No safepoint of the interpreter is in the loop.
    runs_out("Array.from({ length: 4000000000 })");
    runs_out("Array.from({ length: 4000000000 }, function (_, i) { return i; })");
    runs_out("new Array(4000000000).fill(1).length");
    runs_out("var a = new Array(1 << 20).fill(1); var b = []; for (;;) b.push(a.slice());");
    runs_out("var a = new Array(1 << 20).fill(1); for (;;) a = a.concat(a);");
    runs_out("var a = new Array(1 << 20).fill({}); var b = []; for (;;) b.push(a.map(function (x) { return [x]; }));");
    runs_out("var s = '\\u00e9'.repeat(1 << 20); var b = []; for (;;) b.push(s.split(''));");
    runs_out("var s = '[' + '[1,2],'.repeat(300000) + '0]'; var b = []; for (;;) b.push(JSON.parse(s));");
    runs_out_with_table("var a = new Array(1 << 20).fill(1); var b = []; for (;;) b.push(Object.assign({}, a));");
    runs_out("var a = new Array(1 << 20).fill(1); var b = []; for (;;) b.push([...a, ...a]);");
    runs_out("var a = new Array(1 << 20).fill(1); var b = []; for (;;) b.push(new Set(a.keys()));");
    runs_out("var a = new Array(1 << 20).fill(1); var b = []; for (;;) b.push(Object.entries(a));");
    runs_out("var s = 'ab'.repeat(1 << 19); var b = []; for (;;) b.push(s.match(/a/g));");
    runs_out("var s = 'ab'.repeat(1 << 19); var b = []; for (;;) b.push([...s.matchAll(/a/g)]);");
    runs_out("var a = new Array(1 << 20).fill(1); var b = []; for (;;) b.push(a.toSorted());");
    runs_out("[0].forEach(function () { var a = []; for (;;) a.push({ x: 1 }); });");
    runs_out("[3, 2, 1].sort(function () { var a = []; for (;;) a.push({ x: 1 }); });");
    runs_out("function f(n) { var a = new Array(1000).fill(n); return f(n + 1) + a.length; } var b = []; for (;;) { try { f(0); } catch (e) { b.push(new Array(100000).fill(0)); } }");
}

#[test]
fn garbage_does_not_reach_the_limit() {
    if stress() {
        return;
    }
    // All the memory of each step is garbage in the next step. The limit is 32 MiB.
    for script in [
        "for (var i = 0; i < 300; i++) new ArrayBuffer(8 << 20); 'done'",
        "for (var i = 0; i < 300; i++) new Uint8Array(8 << 20).fill(1); 'done'",
        "for (var i = 0; i < 300; i++) 'x'.repeat(1 << 20).toUpperCase(); 'done'",
        "for (var i = 0; i < 100; i++) new Array(1 << 20).fill(i); 'done'",
        "for (var i = 0; i < 100; i++) { var m = new Map(); for (var j = 0; j < 100000; j++) m.set(j, j); } 'done'",
        "for (var i = 0; i < 100; i++) { var o = {}; for (var j = 0; j < 50000; j++) o['k' + j] = j; } 'done'",
        "for (var i = 0; i < 3000000; i++) ({ a: i, b: [i] }); 'done'",
        "[0].forEach(function () { for (var i = 0; i < 300; i++) new ArrayBuffer(8 << 20); }); 'done'",
        "new Array(300).fill(0).forEach(function () { new ArrayBuffer(8 << 20); }); 'done'",
        "new Array(300).fill(0).map(function () { new Array(1 << 19).fill(0); return 0; }); 'done'",
        "var s = ''; for (var i = 0; i < 3000; i++) { s = ''; for (var j = 0; j < 1000; j++) s += 'abcdefghijklmnopqrstuvwxyz'; s.indexOf('q'); } 'done'",
        "function f(n) { return n == 0 ? 0 : 1 + f(n - 1); } for (var i = 0; i < 50; i++) { new ArrayBuffer(8 << 20); f(5000); } 'done'",
    ] {
        let mut e = engine();
        assert_eq!(e.eval_script(script).map_err(|e| e.to_string()), Ok("done".to_string()), "{script}");
        assert!(e.heap_bytes_peak() <= LIMIT, "{script}: the peak is {}", e.heap_bytes_peak());
    }
}

#[test]
fn a_script_cannot_catch_the_end_and_no_finally_block_runs() {
    if stress() {
        return;
    }
    let mut e = engine();
    let r = e.eval_script(
        "var log = []; var a = [];\n\
         function grow() { try { for (;;) a.push({ x: 1 }); } catch (err) { log.push('catch'); for (;;) a.push({}); } finally { log.push('finally'); for (;;) a.push({}); } }\n\
         try { grow(); } catch (err) { log.push('outer catch'); } finally { log.push('outer finally'); }\n\
         log.push('after');",
    );
    assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
    assert_eq!(e.eval_script("a = null; log.join()").unwrap(), "");
    // A generator and an async function do not run their `finally` blocks, and no promise job continues the work.
    let mut e = engine();
    let r = e.eval_script(
        "var log = []; var a = [];\n\
         function* g() { try { yield 1; for (;;) a.push({ x: 1 }); } finally { log.push('generator'); } }\n\
         async function f() { try { await null; for (var x of g()) {} } catch (err) { log.push('async catch'); } finally { log.push('async finally'); } }\n\
         f().then(function () { log.push('then'); }, function () { log.push('rejected'); }); 0",
    );
    assert_eq!(r.unwrap(), "0");
    assert!(matches!(e.run_jobs(), Err(EngineError::OutOfMemory)));
    assert_eq!(e.eval_script("a = null; log.join()").unwrap(), "");
    e.run_jobs().unwrap();
    assert_eq!(e.eval_script("log.join()").unwrap(), "");
}

#[test]
fn the_engine_works_after_the_end() {
    if stress() {
        return;
    }
    let mut e = engine();
    e.eval_script("var keep = { v: 'kept' }; var big = [];").unwrap();
    for _ in 0..3 {
        let r = e.eval_script("for (;;) big.push({ x: [1, 2, 3] });");
        assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
        // The heap is full of live objects. A script that needs memory ends in the same way.
        let r = e.eval_script("var more = []; for (var i = 0; i < 200000; i++) more.push({ i: i }); more.length");
        assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
        // A script that drops the objects makes the engine usable again.
        assert_eq!(e.eval_script("big = []; more = null; keep.v").unwrap(), "kept");
        assert_eq!(e.eval_script("var more = []; for (var i = 0; i < 200000; i++) more.push({ i: i }); more.length").unwrap(), "200000");
        e.eval_script("more = null").unwrap();
    }
    e.gc();
    assert!(e.heap_bytes() < 2 * MIB, "{}", e.heap_bytes());
}

#[test]
fn no_limit_is_the_default() {
    let mut e = Engine::new();
    assert_eq!(e.eval_script("new ArrayBuffer(64 << 20).byteLength + 'x'.repeat(40 << 20).length").unwrap(), (104 << 20).to_string());
    // The limit can go away again.
    e.set_heap_limit(LIMIT);
    assert!(e.eval_script("new ArrayBuffer(64 << 20)").is_err());
    e.set_heap_limit(0);
    assert_eq!(e.eval_script("new ArrayBuffer(64 << 20).byteLength").unwrap(), (64 << 20).to_string());
}

#[test]
fn the_limit_holds_in_the_stress_mode_of_the_collector() {
    let mut e = Engine::new();
    e.set_heap_limit(4 * MIB);
    e.set_gc_stress(1000);
    let r = e.eval_script("var a = []; for (;;) a.push({ x: 1 });");
    assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
    assert!(e.heap_bytes_peak() <= 5 * MIB);
    assert_eq!(e.eval_script("a = null; var b = []; for (var i = 0; i < 100; i++) b[0] = new ArrayBuffer(1 << 20); b = null; 'ok'").unwrap(), "ok");
}

/// Continue a suspended run to its end. Return the result and the number of times that the run suspended.
fn finish(e: &mut Engine, first: Result<RunState, EngineError>) -> (Result<String, EngineError>, usize) {
    let mut state = first;
    let mut count = 0;
    loop {
        match state {
            Ok(RunState::Done(v)) => return (Ok(e.vm().to_rust_string(v).unwrap()), count),
            Ok(RunState::Suspended) => {
                count += 1;
                // A collection from the host between two slices keeps the frames of the suspended run.
                if count % 50 == 0 {
                    e.gc();
                }
                state = e.resume();
            }
            Err(error) => return (Err(error), count),
        }
    }
}

#[test]
fn a_suspended_run_ends_at_the_limit_in_the_stress_mode_of_the_collector() {
    let mut e = Engine::new();
    e.set_heap_limit(4 * MIB);
    e.set_gc_stress(1000);
    e.set_slice_budget(5000);
    // The run fills the heap in many slices. The `finally` block does not run.
    let first = e.eval_script_sliced("var a = [], ran = 0; try { for (;;) a.push({ x: 1 }); } finally { ran = 1; }");
    let (r, count) = finish(&mut e, first);
    assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
    assert!(count > 20, "the run suspended {count} times");
    assert!(!e.is_suspended());
    assert!(e.heap_bytes_peak() <= 5 * MIB, "the peak is {}", e.heap_bytes_peak());
    // The engine starts a new run, and that run suspends and comes to its end.
    let first = e.eval_script_sliced("a = null; var n = 0; for (var i = 0; i < 20000; i++) n += [i, { i: i }].length; ran + ',' + n");
    let (r, count) = finish(&mut e, first);
    assert_eq!(r.unwrap(), "0,40000");
    assert!(count > 5, "the run suspended {count} times");
    e.gc();
    assert!(e.heap_bytes() < 2 * MIB, "the heap holds {} bytes", e.heap_bytes());
}

#[test]
fn the_jobs_of_a_suspended_run_end_at_the_limit() {
    let mut e = Engine::new();
    e.set_heap_limit(4 * MIB);
    e.set_gc_stress(1000);
    e.set_slice_budget(2000);
    // Each job keeps objects and adds the next job: the run of the jobs suspends between them and in them.
    e.eval_script("var a = [], later = 0; function more() { for (var i = 0; i < 500; i++) a.push({ x: i }); Promise.resolve().then(more); } Promise.resolve().then(more); Promise.resolve().then(function () { later = 1; }); 0").unwrap();
    let first = e.run_jobs_sliced();
    let (r, count) = finish(&mut e, first);
    assert!(matches!(r, Err(EngineError::OutOfMemory)), "{r:?}");
    assert!(count > 20, "the run suspended {count} times");
    assert!(e.heap_bytes_peak() <= 5 * MIB, "the peak is {}", e.heap_bytes_peak());
    // The jobs that waited went away with the error.
    assert_eq!(e.eval_script("var n = a.length; a = null; later + ',' + (n > 1000)").unwrap(), "1,true");
    let first = e.run_jobs_sliced();
    assert!(matches!(first, Ok(RunState::Done(_))), "{first:?}");
}

#[test]
fn garbage_of_a_suspended_run_does_not_reach_the_limit() {
    let mut e = Engine::new();
    e.set_heap_limit(4 * MIB);
    e.set_gc_stress(1000);
    e.set_slice_budget(3000);
    // The run makes 64 MiB of garbage in its slices. A value that it keeps across the slices stays correct.
    let first = e.eval_script_sliced("var keep = { list: [] }; for (var i = 0; i < 4000; i++) { var s = new Uint8Array(16384); s[0] = i; if (i % 400 === 0) keep.list.push('v' + s[0]); } keep.list.join()");
    let (r, count) = finish(&mut e, first);
    assert_eq!(r.unwrap(), "v0,v144,v32,v176,v64,v208,v96,v240,v128,v16");
    assert!(count > 5, "the run suspended {count} times");
    assert!(e.heap_bytes_peak() <= 5 * MIB, "the peak is {}", e.heap_bytes_peak());
}

/// A script catches the RangeError of a block that does not fit, and it asks again. Each time, the engine
/// collects before it refuses. The script must not get this work for nothing.
#[test]
fn a_script_that_asks_again_for_a_block_that_does_not_fit_ends() {
    if stress() {
        return;
    }
    // The script keeps something small each time: the heap becomes full, and the call ends.
    runs_out("var keep = []; for (;;) { try { keep.push(new Uint8Array(1 << 20).fill(1)); } catch (e) { keep.push({ e: e }); } }");
    // The script keeps nothing: each collection counts as steps for the items of the heap, so the step limit
    // ends the call after a small number of collections. Each collection counts more than 400000 steps: the
    // limit stops the loop after 116 requests. Without the count, the 1000 requests need fewer steps than
    // the limit, and the loop comes to its end.
    let mut e = engine();
    e.set_step_limit(50_000_000);
    let r = e.eval_script("var keep = []; for (var i = 0; i < 200000; i++) keep.push({ i: i }); for (var n = 0; n < 1000; n++) { try { new Uint8Array(64 << 20); } catch (e) { } }");
    assert!(matches!(r, Err(EngineError::StepLimit)), "{r:?}");
    let requests: usize = e.eval_script("n").unwrap().parse().unwrap();
    assert!(requests < 500, "the step limit stopped the loop after {requests} requests");
}
