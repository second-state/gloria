//! A long task of a worker runs in slices: the page stays live between the slices, and the task comes to its end
//! (docs/browser-design.md, section 9, "Workers"; `src/worker_task.rs`).

mod common;
mod workers;

use common::PLAIN;
use gloria::host::{Clock, ScriptedResponse};
use gloria::work::worker_steps;
use workers::{errors, eval, json, page, run, script, script_errors, Harness, ORIGIN, WATCH};

/// A proof of work: the smallest number `n` for which the hash of `seed + n` starts with `bits` zero bits.
const POW: &str = "function hash(s) { let h = 2166136261; for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); } return h >>> 0; }
function solve(seed, bits) { for (let n = 0; ; n++) { if ((hash(seed + n) >>> (32 - bits)) === 0) return n; } }
function spin(n) { let s = 0; for (let i = 0; i < n; i++) s = (s + i * 7) % 1000003; return s; }
";

/// The same proof of work in Rust.
fn solve(seed: &str, bits: u32) -> u32 {
    (0..)
        .find(|n| {
            let mut h: u32 = 2166136261;
            for b in format!("{seed}{n}").bytes() {
                h = (h ^ b as u32).wrapping_mul(16777619);
            }
            h >> (32 - bits) == 0
        })
        .unwrap()
}

fn spin(n: u64) -> u64 {
    (0..n).fold(0, |s, i| (s + i * 7) % 1000003)
}

fn worker(body: &str) -> String {
    format!("{POW}{body}")
}

/// True while the page says that it has work now.
fn due(h: &Harness, pump: &gloria::page::Pump) -> bool {
    pump.next_timer.is_some_and(|t| t <= h.clock.now())
}

/// Pumps the page until `out` of the page has `count` items. Returns the number of calls, and the number of steps
/// that the tasks of the workers used in the longest call.
fn pump_until(h: &mut Harness, count: usize, mut each: impl FnMut(&mut Harness, usize)) -> (usize, u64) {
    let mut longest = 0;
    for pumps in 1..20_000 {
        h.clock.advance(1.0);
        let before = worker_steps();
        let pump = h.page.pump();
        longest = longest.max(worker_steps() - before);
        if h.page.eval("out.length").unwrap().parse::<usize>().unwrap() >= count {
            return (pumps, longest);
        }
        assert!(due(h, &pump), "the page has a suspended task, and it asks for the next call now");
        each(h, pumps);
    }
    panic!("the worker did not answer");
}

/// Pumps the page until `out` of the page has `count` items, also when the page has no work now (a timer that
/// waits, a request). Returns the number of calls.
fn pump_wait(h: &mut Harness, count: usize) -> usize {
    for pumps in 1..20_000 {
        h.clock.advance(1.0);
        h.page.pump();
        if h.page.eval("out.length").unwrap().parse::<usize>().unwrap() >= count {
            return pumps;
        }
    }
    panic!("the worker did not answer");
}

#[test]
fn a_long_task_runs_in_slices_and_the_page_stays_live() {
    let want = solve("portal", 14);
    assert!(want > 3000, "{want}");
    let source = worker("onmessage = (e) => postMessage(solve(e.data[0], e.data[1]));");

    // Without slices, one call of `pump` runs the whole task.
    let mut whole = page(&[("/pow.js", &source)]);
    whole.page.set_step_budget(0);
    whole.page.set_worker_budget(0, 0);
    whole.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/pow.js')); 0")).unwrap();
    run(&mut whole);
    whole.page.eval("w.postMessage(['portal', 14]); 0").unwrap();
    let before = worker_steps();
    whole.page.pump();
    let whole_steps = worker_steps() - before;
    run(&mut whole);
    assert_eq!(json(&mut whole, "out"), format!(r#"["message:{want}"]"#));

    // With slices, the task needs many times the step budget of a task of the page, and it comes to its end.
    let mut h = common::harness(&format!("<!doctype html>{PLAIN}<button id=b onclick='clicks++'>b</button><script>var clicks = 0, ticks = 0; setInterval(() => ticks++, 1);</script>"));
    h.net.respond("GET", &format!("{ORIGIN}/pow.js"), script(&source));
    h.page.set_step_budget(100_000);
    h.page.set_worker_budget(20_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/pow.js')); 0")).unwrap();
    run(&mut h);
    h.page.eval("w.postMessage(['portal', 14]); 0").unwrap();
    let (pumps, longest) = pump_until(&mut h, 1, |h, pumps| {
        if pumps == 20 {
            // The page handles a click while the task of the worker is suspended.
            h.click_id("b");
            assert_eq!(h.page.eval("clicks").unwrap(), "1");
        }
    });
    assert_eq!(json(&mut h, "out"), format!(r#"["message:{want}"]"#));
    assert!(pumps >= 60, "the task ran in {pumps} calls of pump");
    // The timers of the page ran between the slices.
    let ticks: usize = h.page.eval("ticks").unwrap().parse().unwrap();
    // The clock moves 1 ms for each call, and an interval that repeats has a period of 4 ms at least.
    assert!(ticks >= pumps / 5, "{ticks} timer callbacks in {pumps} calls of pump");
    // One call of `pump` is short: the longest call is much shorter than the whole task.
    assert!(longest > 0 && longest * 8 < whole_steps, "the longest pump: {longest} steps; the whole task in one pump: {whole_steps} steps");
    assert_eq!(errors(&mut h), Vec::<String>::new());
    // The worker has no work: the page does not ask for a call now.
    h.page.eval("clearInterval(1); for (let i = 0; i < 9; i++) clearInterval(i); 0").unwrap();
    let pump = h.page.pump();
    assert!(!due(&h, &pump), "{pump:?}");
}

#[test]
fn two_long_workers_share_the_time() {
    let source = worker("onmessage = (e) => { for (let round = 0; round < 6; round++) { spin(20000); postMessage(e.data + round); } };");
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(30_000, 0);
    h.page.eval("globalThis.out = []; for (const name of ['a', 'b']) { const w = new Worker('/w.js'); w.onmessage = (e) => out.push(e.data); w.postMessage(name); } 0").unwrap();
    let (pumps, _) = pump_until(&mut h, 12, |_, _| {});
    assert!(pumps >= 12, "{pumps}");
    // Each worker makes progress before the other one is at its end, and the messages of one worker keep their order.
    let out: Vec<String> = json(&mut h, "out").trim_matches(['[', ']']).split(',').map(|s| s.trim_matches('"').to_string()).collect();
    for name in ["a", "b"] {
        let own: Vec<&String> = out.iter().filter(|m| m.starts_with(name)).collect();
        assert_eq!(own, (0..6).map(|i| format!("{name}{i}")).collect::<Vec<_>>().iter().collect::<Vec<_>>());
    }
    let first_end = out.iter().position(|m| m.ends_with('5')).unwrap();
    let other = if out[first_end].starts_with('a') { "b" } else { "a" };
    assert!(out[..first_end].iter().filter(|m| m.starts_with(other)).count() >= 4, "{out:?}");
}

#[test]
fn an_async_listener_runs_in_slices() {
    // The loop before the first `await`, the loop after it, and a loop with one `await` for each round.
    let source = worker(
        "onmessage = async (e) => {
           const a = spin(30000);
           const b = await Promise.resolve(spin(10));
           const c = spin(30000);
           let d = 0;
           for (let i = 0; i < 400; i++) d += await i;
           queueMicrotask(() => postMessage('microtask'));
           postMessage([a, b, c, d]);
         };",
    );
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); 0")).unwrap();
    let (pumps, _) = pump_until(&mut h, 2, |_, _| {});
    assert!(pumps >= 30, "{pumps}");
    assert_eq!(json(&mut h, "out"), format!(r#"["message:[{},{},{},79800]","message:\"microtask\""]"#, spin(30000), spin(10), spin(30000)));
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn the_listeners_see_the_same_event_as_in_one_dispatch() {
    let source = worker(
        "const seen = [];
         const note = (tag) => (e) => { spin(3000); seen.push([tag, e.type, e.data, e.target === self, e.currentTarget === self, e.eventPhase].join(':')); };
         addEventListener('message', note('first'));
         addEventListener('message', note('once'), { once: true });
         addEventListener('message', { handleEvent(e) { spin(3000); seen.push('object:' + (this === self) + ':' + e.data); } });
         onmessage = function (e) { spin(3000); seen.push('handler:' + (this === self) + ':' + e.data); if (e.data === 2) throw new RangeError('in the handler'); };
         addEventListener('message', (e) => { seen.push('stop:' + e.data); if (e.data === 2) e.stopImmediatePropagation(); Promise.resolve().then(() => seen.push('job:' + e.data)); });
         addEventListener('message', (e) => { seen.push('last:' + e.data + ':' + e.eventPhase); if (e.data === 3) postMessage(seen); });",
    );
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(2_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); w.postMessage(2); w.postMessage(3); 0")).unwrap();
    let (pumps, _) = pump_until(&mut h, 2, |_, _| {});
    assert!(pumps >= 10, "{pumps}");
    let first = "first:message:1:true:true:2";
    assert_eq!(
        json(&mut h, "out"),
        format!(
            r#"["error:ErrorEvent|Uncaught RangeError: in the handler|w.js|9|true","message:[\"{first}\",\"once:message:1:true:true:2\",\"object:false:1\",\"handler:true:1\",\"stop:1\",\"last:1:2\",\"job:1\",\"{}\",\"object:false:2\",\"handler:true:2\",\"stop:2\",\"job:2\",\"{}\",\"object:false:3\",\"handler:true:3\",\"stop:3\",\"last:3:2\"]"]"#,
            first.replace(":1:", ":2:"),
            first.replace(":1:", ":3:")
        )
    );
}

#[test]
fn terminate_ends_a_suspended_task() {
    let source = worker("onmessage = () => { postMessage('start'); for (;;) spin(1000); };");
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(20_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); 0")).unwrap();
    let (_, _) = pump_until(&mut h, 1, |_, _| {});
    for _ in 0..10 {
        let pump = h.page.pump();
        assert!(due(&h, &pump));
    }
    assert_eq!(h.page.worker_stats().engines, 1);
    let heap = h.page.worker_stats().page_heap;
    eval(&mut h, "w.terminate(); 0");
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    assert_eq!(json(&mut h, "out"), r#"["message:\"start\""]"#);
    assert_eq!(errors(&mut h), Vec::<String>::new());
    // The page has no work, and its heap did not grow by the task.
    let pump = h.page.pump();
    assert!(!due(&h, &pump), "{pump:?}");
    h.page.gc();
    assert!(h.page.worker_stats().page_heap <= heap + 64);
}

#[test]
fn a_navigation_and_the_removal_of_a_frame_end_a_suspended_task() {
    let source = worker("onmessage = () => { postMessage('start'); for (;;) spin(1000); };");
    let mut h = common::empty();
    h.net.respond("GET", &format!("{ORIGIN}/w.js"), script(&source));
    h.net.respond(
        "GET",
        &format!("{ORIGIN}/"),
        ScriptedResponse::html("<!doctype html><body><iframe id=f src='/frame'></iframe><script>var out = []; var w = new Worker('/w.js'); w.onmessage = (e) => out.push(e.data); w.postMessage(1);</script>"),
    );
    h.net.respond("GET", &format!("{ORIGIN}/frame"), ScriptedResponse::html("<!doctype html><body><script>var w = new Worker('/w.js'); w.onmessage = (e) => parent.out.push('frame ' + e.data); w.postMessage(1);</script>"));
    h.net.respond("GET", &format!("{ORIGIN}/next"), ScriptedResponse::html("<!doctype html><body>next<script>var out = [];</script>"));
    h.page.set_worker_budget(20_000, 0);
    h.page.navigate(&format!("{ORIGIN}/"));
    let (_, _) = pump_until(&mut h, 2, |_, _| {});
    assert_eq!(h.page.worker_stats().engines, 2);
    // The frame goes away: its worker ends in the middle of its task. The worker of the page goes on.
    h.page.eval("document.getElementById('f').remove(); 0").unwrap();
    for _ in 0..5 {
        h.clock.advance(1.0);
        let pump = h.page.pump();
        assert!(due(&h, &pump));
    }
    assert_eq!(h.page.worker_stats().engines, 1);
    // The page shows another document: the worker ends.
    h.page.navigate(&format!("{ORIGIN}/next"));
    run(&mut h);
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    assert_eq!(h.page.eval("document.body.firstChild.data + out.length").unwrap(), "next0");
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn the_budget_of_a_task_ends_an_endless_task() {
    let source = worker("onmessage = (e) => { if (e.data === 'spin') for (;;) spin(100); postMessage('alive'); };");
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(10_000, 400_000);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage('spin'); w.postMessage('next'); 0")).unwrap();
    let (pumps, _) = pump_until(&mut h, 2, |_, _| {});
    // The task used its budget in slices: 400 000 steps are 40 slices.
    assert!((38..=45).contains(&pumps), "{pumps}");
    run(&mut h);
    // The worker lives.
    assert_eq!(
        json(&mut h, "out"),
        r#"["error:ErrorEvent|A task of the worker used more steps than the budget of a task. The page stopped the task.|w.js|0|true","message:\"alive\""]"#
    );
    assert_eq!(script_errors(&mut h).len(), 1);
    // Microtasks without an end stop in the same way. Each one makes the next one: no chain of promises grows.
    h.net.respond("GET", &format!("{ORIGIN}/jobs.js"), script("onmessage = (e) => { if (e.data === 'spin') { const again = () => { Promise.resolve().then(again); }; again(); } else postMessage('after'); };"));
    h.page.eval("out.length = 0; globalThis.j = watch(new Worker('/jobs.js')); j.postMessage('spin'); j.postMessage('next'); 0").unwrap();
    let (pumps, _) = pump_until(&mut h, 2, |_, _| {});
    assert!(pumps >= 30, "{pumps}");
    assert_eq!(json(&mut h, "out.map((x) => x.slice(0, 16))"), r#"["error:ErrorEvent","message:\"after\""]"#);
}

#[test]
fn messages_and_network_events_wait_for_the_end_of_the_task() {
    let source = worker(
        "let order = [];
         onmessage = (e) => {
           if (e.data !== 'long') { order.push(e.data); if (e.data === 'report') postMessage(order); return; }
           fetch('/data.txt').then((r) => r.text()).then((t) => order.push('fetch ' + t));
           setTimeout(() => order.push('timer'), 0);
           spin(60000);
           order.push('end of the long task');
         };",
    );
    let mut h = page(&[("/w.js", &source)]);
    h.net.respond("GET", &format!("{ORIGIN}/data.txt"), ScriptedResponse::new(200, "text/plain", b"body"));
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage('long'); w.postMessage('second'); 0")).unwrap();
    let mut posted = false;
    for round in 0..400 {
        h.clock.advance(1.0);
        h.page.pump();
        if round == 3 {
            // The owner posts while the task is suspended: the messages wait in their order.
            h.page.eval("w.postMessage('third'); 0").unwrap();
            posted = true;
        }
    }
    assert!(posted);
    eval(&mut h, "w.postMessage('report'); 0");
    let out = json(&mut h, "out");
    assert!(out.starts_with(r#"["message:[\"end of the long task\","#), "{out}");
    for (before, after) in [("second", "third"), ("third", "report"), ("end of the long task", "fetch body"), ("end of the long task", "timer")] {
        assert!(out.find(before).unwrap() < out.find(after).unwrap(), "{before} comes before {after}: {out}");
    }
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_long_task_with_importscripts_and_a_synchronous_request() {
    let source = worker(
        "onmessage = () => {
           const a = spin(40000);
           importScripts('/lib.js');
           const b = spin(40000);
           const x = new XMLHttpRequest(); x.open('GET', '/data.txt', false); x.send();
           const c = spin(40000);
           postMessage([a === b && b === c, lib(a), x.responseText, [1, 2, 3].map((v) => spin(20000) + v).length]);
         };",
    );
    let mut h = page(&[("/w.js", &source), ("/lib.js", "function lib(v) { return 'lib ' + spin(30000) + ' ' + v; }; spin(30000);")]);
    h.net.respond("GET", &format!("{ORIGIN}/data.txt"), ScriptedResponse::new(200, "text/plain", b"body"));
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); 0")).unwrap();
    let (pumps, _) = pump_until(&mut h, 1, |_, _| {});
    assert!(pumps >= 15, "{pumps}");
    assert_eq!(json(&mut h, "out"), format!(r#"["message:[true,\"lib {} {}\",\"body\",3]"]"#, spin(30000), spin(40000)));
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn close_in_a_long_task_lets_the_task_end() {
    let source = worker("onmessage = (e) => { close(); postMessage('closing'); const v = spin(50000); postMessage(v); };");
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); w.postMessage(2); 0")).unwrap();
    let (pumps, _) = pump_until(&mut h, 2, |_, _| {});
    assert!(pumps >= 10, "{pumps}");
    run(&mut h);
    assert_eq!(json(&mut h, "out"), format!(r#"["message:\"closing\"","message:{}"]"#, spin(50000)));
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
}

#[test]
fn a_worker_of_a_worker_waits_for_the_long_task_of_its_owner() {
    let mut h = page(&[
        ("/outer.js", &worker("const inner = new Worker('/inner.js'); const got = []; inner.onmessage = (e) => { got.push(e.data); if (e.data === 'pong') postMessage(got); };
            onmessage = () => { inner.postMessage('ping'); got.push('start'); spin(80000); got.push('end'); };")),
        ("/inner.js", "postMessage('ready'); onmessage = () => postMessage('pong');"),
    ]);
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/outer.js')); 0")).unwrap();
    run(&mut h);
    h.page.eval("w.postMessage(1); 0").unwrap();
    let (pumps, _) = pump_until(&mut h, 1, |_, _| {});
    assert!(pumps >= 10, "{pumps}");
    // The answer of the inner worker came while the task of its owner was suspended. The owner got it after the task.
    assert_eq!(json(&mut h, "out"), r#"["message:[\"ready\",\"start\",\"end\",\"pong\"]"]"#);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn the_slice_is_not_longer_than_the_step_budget_of_the_page() {
    // A host that sets a small step budget gets slices of that size at most.
    let source = worker("onmessage = () => postMessage(spin(60000));");
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_step_budget(10_000);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); 0")).unwrap();
    let (pumps, longest) = pump_until(&mut h, 1, |_, _| {});
    assert!(pumps >= 30, "{pumps}");
    assert!(longest > 0 && longest < 20_000, "{longest} steps");
    assert_eq!(json(&mut h, "out"), format!(r#"["message:{}"]"#, spin(60000)));
}

#[test]
fn a_part_that_cannot_suspend_has_the_step_budget_of_the_page() {
    // A loop in a callback of a native function, and a listener that is a bound function: the engine cannot
    // suspend them. The budget of a whole task of a worker is large, but the page stops these tasks early.
    let source = worker(
        "addEventListener('message', (e) => { if (e.data === 'callback') [0].map(() => { for (;;) spin(100); }); });
         addEventListener('message', function (e) { if (e.data === 'bound') for (;;) spin(100); }.bind(null));
         addEventListener('message', (e) => { if (e.data === 'short') postMessage([1, 2, 3].map((v) => spin(5000) + v).length); });",
    );
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_step_budget(300_000);
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage('callback'); w.postMessage('bound'); w.postMessage('short'); 0")).unwrap();
    let (pumps, longest) = pump_until(&mut h, 3, |_, _| {});
    assert!(pumps <= 12, "{pumps}");
    assert!(longest > 0 && longest < 400_000, "{longest} steps");
    // A callback that is shorter than the budget runs to its end.
    assert_eq!(json(&mut h, "out.map((x) => x.slice(0, 16))"), r#"["error:ErrorEvent","error:ErrorEvent","message:3"]"#);
}

#[test]
fn a_long_timer_callback_runs_in_slices() {
    let source = worker("setTimeout((a, b) => { const v = spin(60000); postMessage([a, b.x, v]); }, 0, 'arg', { x: 1 }); onmessage = (e) => postMessage('message ' + e.data);");
    let mut h = common::harness(&format!("<!doctype html>{PLAIN}<button id=b onclick='clicks++'>b</button><script>var clicks = 0;</script>"));
    h.net.respond("GET", &format!("{ORIGIN}/w.js"), script(&source));
    h.page.set_step_budget(100_000);
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); 0")).unwrap();
    let (pumps, longest) = pump_until(&mut h, 2, |h, pumps| {
        if pumps == 10 {
            // The page handles a click while the timer task of the worker is suspended.
            h.click_id("b");
            assert_eq!(h.page.eval("clicks").unwrap(), "1");
        }
    });
    // The callback needs many slices. The message waits for the end of the timer task.
    assert!(pumps >= 30, "{pumps}");
    assert!(longest > 0 && longest < 20_000, "{longest} steps");
    assert_eq!(json(&mut h, "out"), format!(r#"["message:[\"arg\",1,{}]","message:\"message 1\""]"#, spin(60000)));
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn the_budget_of_a_task_ends_an_endless_timer() {
    let source = worker(
        "setTimeout(() => { for (;;) spin(100); }, 0);
         setTimeout(() => postMessage('later timer'), 5);
         onmessage = (e) => postMessage('message ' + e.data);",
    );
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(10_000, 400_000);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); 0")).unwrap();
    let (pumps, _) = pump_until(&mut h, 3, |_, _| {});
    // The task used its budget in slices: 400 000 steps are 40 slices.
    assert!((38..=45).contains(&pumps), "{pumps}");
    // The worker lives: its later timer and its message run, in their order.
    assert_eq!(
        json(&mut h, "out"),
        r#"["error:ErrorEvent|A task of the worker used more steps than the budget of a task. The page stopped the task.|w.js|0|true","message:\"later timer\"","message:\"message 1\""]"#
    );
    assert_eq!(script_errors(&mut h).len(), 1);
}

#[test]
fn an_interval_with_a_long_callback() {
    // The next call of an interval does not start while the last one is suspended.
    let source = worker("let n = 0, active = false; const id = setInterval(() => { if (active) postMessage('again'); active = true; spin(30000); n++; postMessage(n); active = false; if (n === 3) clearInterval(id); }, 1);");
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); 0")).unwrap();
    let pumps = pump_wait(&mut h, 3);
    assert!(pumps >= 30, "{pumps}");
    run(&mut h);
    assert_eq!(json(&mut h, "out"), r#"["message:1","message:2","message:3"]"#);
    assert_eq!(errors(&mut h), Vec::<String>::new());
    // The interval was cleared: the worker has no work.
    let pump = h.page.pump();
    assert!(!due(&h, &pump), "{pump:?}");
}

#[test]
fn terminate_ends_a_suspended_timer_task() {
    let source = worker("setTimeout(() => { postMessage('start'); for (;;) spin(1000); }, 0);");
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(20_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); 0")).unwrap();
    let (_, _) = pump_until(&mut h, 1, |_, _| {});
    for _ in 0..10 {
        let pump = h.page.pump();
        assert!(due(&h, &pump));
        assert!(h.page.has_suspended_task());
    }
    eval(&mut h, "w.terminate(); 0");
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    assert!(!h.page.has_suspended_task());
    assert_eq!(json(&mut h, "out"), r#"["message:\"start\""]"#);
    assert_eq!(errors(&mut h), Vec::<String>::new());
    let pump = h.page.pump();
    assert!(!due(&h, &pump), "{pump:?}");
}

#[test]
fn the_values_of_a_suspended_task_survive_the_collections() {
    // The function, its arguments, and the values of its frame have no other reference while the task is
    // suspended. The loop makes garbage, so the engine of the worker collects between and in the slices
    // (each safepoint collects with GLORIA_GC_STRESS=1).
    let source = worker(
        "setTimeout((list, tag) => {
           const local = { tag };
           let junk = 0;
           for (let i = 0; i < 3000; i++) { junk += [i, { i }, 'x' + i].length; if (i % 100 === 0) list.push(i); }
           postMessage([local.tag, list.length, list[29], junk]);
         }, 0, [], 'kept');",
    );
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(2_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); 0")).unwrap();
    let (pumps, _) = pump_until(&mut h, 1, |_, _| {});
    assert!(pumps >= 10, "{pumps}");
    assert_eq!(json(&mut h, "out"), r#"["message:[\"kept\",30,2900,9000]"]"#);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn the_script_of_a_worker_runs_in_slices() {
    // The messages and the timers wait for the end of the script.
    let source = worker("const v = spin(60000); setTimeout(() => postMessage('timer'), 0); onmessage = (e) => postMessage('message ' + e.data); postMessage(v);");
    let mut h = page(&[("/w.js", &source)]);
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); 0")).unwrap();
    let (pumps, _) = pump_until(&mut h, 3, |_, _| {});
    assert!(pumps >= 30, "{pumps}");
    assert_eq!(json(&mut h, "out"), format!(r#"["message:{}","message:\"timer\"","message:\"message 1\""]"#, spin(60000)));
    assert_eq!(errors(&mut h), Vec::<String>::new());
    // A script without an end stops at the budget of a task. The worker lives and gets its messages.
    h.net.respond("GET", &format!("{ORIGIN}/endless.js"), script("onmessage = (e) => postMessage('alive ' + e.data); for (;;) {}"));
    h.page.set_worker_budget(10_000, 300_000);
    h.page.eval("out.length = 0; globalThis.e = watch(new Worker('/endless.js')); e.postMessage(1); 0").unwrap();
    let (pumps, _) = pump_until(&mut h, 2, |_, _| {});
    assert!(pumps >= 25, "{pumps}");
    assert_eq!(json(&mut h, "out.map((x) => x.slice(0, 16))"), r#"["error:ErrorEvent","message:\"alive 1"]"#);
    // A SyntaxError of the script is an error of the worker, as before.
    h.net.respond("GET", &format!("{ORIGIN}/bad.js"), script("let a = ;"));
    eval(&mut h, "out.length = 0; watch(new Worker('/bad.js')); 0");
    assert_eq!(json(&mut h, "out.map((x) => x.split('|').slice(0, 2).join('|'))"), r#"["error:ErrorEvent|Uncaught SyntaxError: unexpected `;`"]"#);
}

#[test]
fn the_reactions_to_a_response_run_in_slices() {
    let source = worker("onmessage = () => fetch('/data.txt').then((r) => r.text()).then((t) => postMessage(t + ' ' + spin(60000)));");
    let mut h = page(&[("/w.js", &source)]);
    h.net.respond("GET", &format!("{ORIGIN}/data.txt"), ScriptedResponse::new(200, "text/plain", b"body"));
    h.page.set_worker_budget(10_000, 0);
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); 0")).unwrap();
    let pumps = pump_wait(&mut h, 1);
    assert!(pumps >= 30, "{pumps}");
    assert_eq!(json(&mut h, "out"), format!(r#"["message:\"body {}\""]"#, spin(60000)));
    assert_eq!(errors(&mut h), Vec::<String>::new());
}
