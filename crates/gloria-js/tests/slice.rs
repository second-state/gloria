//! Runs that can suspend: `Engine::eval_script_sliced`, `call_sliced`, `run_jobs_sliced`, `resume`, and
//! `cancel_suspended` (docs/js-engine-design.md, section 5b).

use gloria_js::{Engine, EngineError, RunState, Value};

/// Continue a run to its end. Return the value and the number of times that the run suspended.
/// `between` runs at each suspension.
fn finish(e: &mut Engine, first: Result<RunState, EngineError>, mut between: impl FnMut(&mut Engine)) -> Result<(Value, usize), EngineError> {
    let mut state = first?;
    let mut count = 0;
    loop {
        match state {
            RunState::Done(v) => return Ok((v, count)),
            RunState::Suspended => {
                assert!(e.is_suspended());
                count += 1;
                between(e);
                state = e.resume()?;
            }
        }
    }
}

fn text(e: &mut Engine, v: Value) -> String {
    e.vm().to_rust_string(v).unwrap()
}

/// Run a script in slices of `budget` steps. Return its last value and the number of suspensions.
fn sliced(source: &str, budget: u64) -> (Result<String, EngineError>, usize) {
    let mut e = Engine::new();
    e.set_slice_budget(budget);
    let first = e.eval_script_sliced(source);
    match finish(&mut e, first, |_| {}) {
        Ok((v, count)) => (Ok(text(&mut e, v)), count),
        Err(error) => (Err(error), 0),
    }
}

fn whole(source: &str) -> Result<String, EngineError> {
    Engine::new().eval_script(source)
}

/// The script gives the same result with slices of some sizes as without slices, and it suspends.
fn same(source: &str) {
    let want = whole(source);
    for budget in [1, 7, 100, 1000] {
        let (got, count) = sliced(source, budget);
        assert_eq!(got, want, "slices of {budget} steps");
        assert!(count > 0, "slices of {budget} steps: the run did not suspend");
    }
}

/// A global variable of the engine, read without a run of the interpreter.
fn global(e: &mut Engine, name: &str) -> Value {
    let vm = e.vm();
    let key = vm.key(name);
    let g = vm.realm.global;
    vm.get(g, key, Value::obj(g)).unwrap()
}

#[test]
fn a_long_loop_gives_the_same_result() {
    let source = "var h = 7; for (var i = 0; i < 20000; i++) { h = (h * 31 + i) % 1000003; } h";
    let want = whole(source).unwrap();
    let (got, count) = sliced(source, 1000);
    assert_eq!(got.unwrap(), want);
    assert!(count >= 100, "{count}");
    same(source);
}

#[test]
fn without_a_budget_a_run_does_not_suspend() {
    let mut e = Engine::new();
    let state = e.eval_script_sliced("var n = 0; for (var i = 0; i < 100000; i++) n += i; n").unwrap();
    let RunState::Done(v) = state else { panic!("the run suspended") };
    assert_eq!(text(&mut e, v), "4999950000");
    assert!(!e.is_suspended());
    assert_eq!(e.resume().unwrap(), RunState::Done(Value::UNDEFINED));
}

#[test]
fn nested_calls_and_closures() {
    same(
        "function counter() { var n = 0; return function (by) { n += by; return n; }; }
         function fib(n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }
         var add = counter(), other = counter();
         for (var i = 0; i < 300; i++) { add(i); other(1); }
         class A { constructor(x) { this.x = x; } get twice() { return this.x * 2; } }
         class B extends A { constructor(x) { super(x + 1); } }
         var sum = 0;
         for (var i = 0; i < 50; i++) sum += new B(i).twice;
         [add(0), other(0), fib(15), sum].join()",
    );
}

#[test]
fn try_catch_and_finally() {
    same(
        "var log = [];
         function deep(n) { if (n === 0) throw new RangeError('bottom'); try { return deep(n - 1); } finally { log.push(n); } }
         function spin(n) { for (var i = 0; i < n; i++) {} return n; }
         var caught = '';
         try { spin(200); deep(20); } catch (e) { spin(200); caught = e.name + ':' + e.message; } finally { spin(200); log.push('end'); }
         function early() { for (var i = 0; ; i++) { try { if (i === 150) return i; } finally { log.push(i === 150 ? 'out' : ''); } } }
         caught + '|' + early() + '|' + log.filter(Boolean).join()",
    );
}

#[test]
fn an_error_that_is_pending_in_a_finally_block_survives_a_suspension() {
    same(
        "function f() { try { throw new Error('first'); } finally { for (var i = 0; i < 500; i++) {} } }
         var out; try { f(); } catch (e) { out = e.message; } out",
    );
}

#[test]
fn generators_run_to_the_same_result() {
    same(
        "function* range(n) { for (var i = 0; i < n; i++) yield i; }
         function* twice(n) { yield* range(n); yield* range(n); }
         var sum = 0;
         for (var x of twice(200)) sum += x;
         var g = range(3); g.next();
         sum + ':' + [...g].join()",
    );
}

#[test]
fn a_callback_of_a_native_function_does_not_suspend() {
    // `inside` is true only while `map` runs its callback: no suspension sees it.
    let source = "var inside = false, out = 0;
         function work() { for (var i = 0; i < 300; i++) out += i; }
         for (var k = 0; k < 20; k++) { [1, 2, 3].map(function () { inside = true; work(); inside = false; }); work(); }
         out";
    let want = whole(source).unwrap();
    let mut e = Engine::new();
    e.set_slice_budget(50);
    let first = e.eval_script_sliced(source);
    let (v, count) = finish(&mut e, first, |e| assert_eq!(global(e, "inside"), Value::FALSE)).unwrap();
    assert_eq!(text(&mut e, v), want);
    assert!(count > 20, "{count}");
}

#[test]
fn getters_proxies_json_and_eval_do_not_suspend() {
    same(
        "var o = { get slow() { var n = 0; for (var i = 0; i < 200; i++) n += i; return n; } };
         var p = new Proxy({}, { get(t, k) { var n = 0; for (var i = 0; i < 200; i++) n++; return n + k.length; } });
         var revived = JSON.parse('[1,2,3,4]', function (k, v) { for (var i = 0; i < 100; i++) {} return typeof v === 'number' ? v * 2 : v; });
         function tag(strings, v) { for (var i = 0; i < 200; i++) {} return strings[0] + v; }
         var sorted = [5, 3, 9, 1].sort(function (a, b) { for (var i = 0; i < 50; i++) {} return a - b; });
         var e = eval('var t = 0; for (var i = 0; i < 300; i++) t += i; t');
         [o.slow, p.name, revived.join('+'), tag`x${1}`, sorted.join(''), e, String({ toString() { for (var i = 0; i < 99; i++) {} return 's'; } })].join()",
    );
}

#[test]
fn the_error_after_a_resume_has_the_same_stack() {
    let source = "function inner() { for (var i = 0; i < 2000; i++) {} throw new TypeError('late'); }
         function outer() { return inner(); }
         outer();";
    let mut plain = Engine::new();
    plain.set_script_name("job.js");
    let want = plain.eval_script(source).unwrap_err();
    let mut e = Engine::new();
    e.set_script_name("job.js");
    e.set_slice_budget(100);
    let first = e.eval_script_sliced(source);
    let got = finish(&mut e, first, |_| {}).unwrap_err();
    assert_eq!(got, want);
    let EngineError::Thrown { stack: Some(stack), pos: Some(pos), .. } = got else { panic!("{got:?}") };
    assert_eq!((pos.file.as_str(), pos.line), ("job.js", 1));
    assert!(stack.contains("at inner (job.js:1:") && stack.contains("at outer (job.js:2:"), "{stack}");
    // The engine runs the next script.
    assert_eq!(e.eval_script("1 + 1").unwrap(), "2");
}

#[test]
fn deep_recursion_ends_with_the_same_error() {
    same("function r(n) { return r(n + 1) + 1; } var m; try { r(0); } catch (e) { m = e instanceof RangeError; } m");
}

#[test]
fn the_engine_refuses_a_second_run_while_one_is_suspended() {
    let mut e = Engine::new();
    e.set_slice_budget(100);
    e.eval_script("var done = false; function f() { for (var i = 0; i < 5000; i++) {} done = true; return 7; }").unwrap();
    let f = global(&mut e, "f");
    assert_eq!(e.call_sliced(f, Value::UNDEFINED, &[]).unwrap(), RunState::Suspended);
    assert!(e.is_suspended());
    assert_eq!(e.eval_script("done = 1"), Err(EngineError::Suspended));
    assert_eq!(e.eval_script_sliced("done = 1"), Err(EngineError::Suspended));
    assert_eq!(e.call(f, Value::UNDEFINED, &[]), Err(EngineError::Suspended));
    assert_eq!(e.call_sliced(f, Value::UNDEFINED, &[]), Err(EngineError::Suspended));
    assert_eq!(e.run_jobs(), Err(EngineError::Suspended));
    assert_eq!(e.run_jobs_sliced(), Err(EngineError::Suspended));
    assert_eq!(e.eval_module("export {}", "m.js"), Err(EngineError::Suspended));
    // The run that was suspended is whole.
    let first = e.resume();
    let (v, count) = finish(&mut e, first, |_| {}).unwrap();
    assert_eq!(v, Value::int(7));
    assert!(count > 10);
    assert_eq!(global(&mut e, "done"), Value::TRUE);
    assert_eq!(e.eval_script("done").unwrap(), "true");
}

#[test]
fn the_jobs_of_a_suspended_run_wait_for_its_end() {
    let mut e = Engine::new();
    e.set_slice_budget(200);
    e.eval_script("var log = []; function f() { Promise.resolve().then(function () { log.push('job'); }); for (var i = 0; i < 3000; i++) {} log.push('end'); }").unwrap();
    let f = global(&mut e, "f");
    let first = e.call_sliced(f, Value::UNDEFINED, &[]);
    finish(&mut e, first, |e| {
        assert_eq!(e.run_jobs(), Err(EngineError::Suspended));
        let log = global(e, "log");
        assert_eq!(text(e, log), "");
    })
    .unwrap();
    e.run_jobs().unwrap();
    assert_eq!(e.eval_script("log.join()").unwrap(), "end,job");
}

#[test]
fn an_async_function_suspends_before_and_after_an_await() {
    let source = "var out = [];
         async function work(n) {
           var a = 0;
           for (var i = 0; i < n; i++) a += i;
           out.push('first ' + a);
           var b = await Promise.resolve(5);
           for (var i = 0; i < n; i++) b += i;
           out.push('second ' + b);
           try { await Promise.reject(new Error('no')); } catch (e) { for (var i = 0; i < n; i++) {} out.push(e.message); }
           return b;
         }
         async function main() { out.push('result ' + await work(3000)); }";
    let mut plain = Engine::new();
    plain.eval_script(source).unwrap();
    plain.eval_script("main()").unwrap();
    plain.run_jobs().unwrap();
    let want = plain.eval_script("out.join()").unwrap();
    assert_eq!(want, "first 4498500,second 4498505,no,result 4498505");

    let mut e = Engine::new();
    e.set_slice_budget(500);
    e.eval_script(source).unwrap();
    let main = global(&mut e, "main");
    let first = e.call_sliced(main, Value::UNDEFINED, &[]);
    // The first part of the function runs in the call, and it suspends there.
    let (promise, in_call) = finish(&mut e, first, |_| {}).unwrap();
    assert!(in_call >= 5, "{in_call}");
    assert!(promise.is_object());
    assert_eq!(e.eval_script("out.join()").unwrap(), "first 4498500");
    // The parts after each `await` run in jobs, and they suspend there.
    let first = e.run_jobs_sliced();
    let (_, in_jobs) = finish(&mut e, first, |_| {}).unwrap();
    assert!(in_jobs >= 10, "{in_jobs}");
    assert_eq!(e.eval_script("out.join()").unwrap(), want);
}

#[test]
fn the_handler_of_a_reaction_suspends_and_its_promise_settles() {
    let source = "var out = [];
         Promise.resolve(3).then(function (v) { var n = v; for (var i = 0; i < 2000; i++) n += 1; return n; })
           .then(function (v) { out.push(v); throw new Error('stop'); })
           .catch(function (e) { for (var i = 0; i < 2000; i++) {} out.push(e.message); });
         Promise.resolve().then(() => out.push('other'));";
    let mut plain = Engine::new();
    plain.eval_script(source).unwrap();
    plain.run_jobs().unwrap();
    let want = plain.eval_script("out.join()").unwrap();
    let mut e = Engine::new();
    e.set_slice_budget(300);
    e.eval_script(source).unwrap();
    let first = e.run_jobs_sliced();
    let (_, count) = finish(&mut e, first, |_| {}).unwrap();
    assert!(count >= 10, "{count}");
    assert_eq!(e.eval_script("out.join()").unwrap(), want);
    assert_eq!(want, "other,2003,stop");
}

#[test]
fn many_short_jobs_suspend_between_two_jobs() {
    let mut e = Engine::new();
    e.set_slice_budget(200);
    e.eval_script("var n = 0; async function loop() { for (var i = 0; i < 500; i++) { await null; n++; } } loop();").unwrap();
    let first = e.run_jobs_sliced();
    let (_, count) = finish(&mut e, first, |_| {}).unwrap();
    assert!(count >= 10, "{count}");
    assert_eq!(e.eval_script("n").unwrap(), "500");
}

#[test]
fn the_step_limit_counts_all_slices() {
    let mut e = Engine::new();
    e.set_slice_budget(1000);
    e.set_step_limit(100_000);
    let first = e.eval_script_sliced("for (;;) {}");
    assert_eq!(finish(&mut e, first, |_| {}), Err(EngineError::StepLimit));
    assert!(!e.is_suspended());
    assert_eq!(e.eval_script("2").unwrap(), "2");
    // The same loop in the callback of a native function: it cannot suspend, and the step limit ends it.
    assert_eq!(e.eval_script_sliced("[1].forEach(function () { for (;;) {} })"), Err(EngineError::StepLimit));
    // A run suspends about one time for each slice.
    let first = e.eval_script_sliced("for (var i = 0; i < 10000; i++) {}");
    let (_, count) = finish(&mut e, first, |_| {}).unwrap();
    let slices = e.vm_ref().steps / 1000;
    assert!(slices > 20 && (count as u64).abs_diff(slices) <= 1, "{count} suspensions in {slices} slices");
}

#[test]
fn the_gc_sees_the_frames_of_a_suspended_run() {
    let source = "function node(n) { return { n: n, text: 'node ' + n, next: null }; }
         function build(n) { var head = null; for (var i = 0; i < n; i++) { var x = node(i); x.next = head; head = x; } return head; }
         function count(list) { var c = 0; for (; list; list = list.next) c += list.text.length; return c; }
         var total = 0;
         for (var round = 0; round < 20; round++) { var list = build(100); [1].map(function () { build(10); }); total += count(list); }
         Promise.resolve(build(50)).then(function (list) { var keep = build(60); for (var i = 0; i < 300; i++) node(i); total += count(list) + count(keep); });
         total";
    let mut plain = Engine::new();
    let want = plain.eval_script(source).unwrap();
    plain.run_jobs().unwrap();
    let want_total = plain.eval_script("total").unwrap();

    let mut e = Engine::new();
    e.set_gc_stress(1);
    e.set_slice_budget(97);
    let first = e.eval_script_sliced(source);
    let (v, count) = finish(&mut e, first, |e| {
        e.gc();
    })
    .unwrap();
    assert_eq!(text(&mut e, v), want);
    assert!(count > 100, "{count}");
    let first = e.run_jobs_sliced();
    let (_, in_jobs) = finish(&mut e, first, |e| {
        e.gc();
    })
    .unwrap();
    assert!(in_jobs > 5, "{in_jobs}");
    assert_eq!(e.eval_script("total").unwrap(), want_total);
}

#[test]
fn a_canceled_run_frees_its_memory() {
    let mut e = Engine::new();
    e.set_slice_budget(1000);
    e.eval_script(
        "var ended = 0;
         function hold() { var keep = []; for (var i = 0; ; i++) { if (keep.length < 5000) keep.push({ i: i, s: 'item ' + i }); } }
         async function waits() { try { await hold(); } finally { ended++; } }",
    )
    .unwrap();
    e.gc();
    let before = e.heap_size();
    let waits = global(&mut e, "waits");
    let mut state = e.call_sliced(waits, Value::UNDEFINED, &[]).unwrap();
    for _ in 0..200 {
        assert_eq!(state, RunState::Suspended);
        state = e.resume().unwrap();
    }
    e.gc();
    assert!(e.heap_size() > before + 5000, "the suspended run holds its objects");
    e.cancel_suspended();
    assert!(!e.is_suspended());
    e.gc();
    assert!(e.heap_size() <= before + 8, "{} items stay; before the run: {before}", e.heap_size());
    // No code of the canceled run runs later, and the engine is ready for the next run.
    e.run_jobs().unwrap();
    assert_eq!(e.eval_script("ended").unwrap(), "0");
    e.cancel_suspended();
}

#[test]
fn a_canceled_run_of_the_jobs_drops_the_jobs() {
    let mut e = Engine::new();
    e.set_slice_budget(100);
    e.eval_script("var n = 0; for (var i = 0; i < 50; i++) Promise.resolve().then(function () { for (var k = 0; k < 100; k++) {} n++; });").unwrap();
    assert_eq!(e.run_jobs_sliced().unwrap(), RunState::Suspended);
    e.cancel_suspended();
    e.run_jobs().unwrap();
    let n: u32 = e.eval_script("n").unwrap().parse().unwrap();
    assert!(n < 50, "{n}");
}

#[test]
fn a_function_that_is_not_a_closure_runs_without_slices() {
    let mut e = Engine::new();
    e.set_slice_budget(10);
    e.eval_script("var bound = function () { for (var i = 0; i < 1000; i++) {} return this.v; }.bind({ v: 4 });").unwrap();
    let bound = global(&mut e, "bound");
    assert_eq!(e.call_sliced(bound, Value::UNDEFINED, &[]).unwrap(), RunState::Done(Value::int(4)));
}
