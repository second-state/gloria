//! The life of a dedicated worker: `terminate()`, `close()`, the timers, the limits of a page, a worker of a
//! worker, the end of the document of the owner, and the garbage collector.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use workers::{errors, eval, json, page, run, script, WATCH};

const ECHO: &str = "onmessage = (e) => postMessage(e.data);";
const TICK: &str = "let n = 0; setInterval(() => postMessage(++n), 10);";

fn tick(h: &mut Harness, ms: f64) {
    h.clock.advance(ms);
    run(h);
}

#[test]
fn terminate_ends_the_worker_and_drops_the_messages_that_wait() {
    let mut h = page(&[("/echo.js", ECHO)]);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/echo.js')); w.postMessage('first'); 0"));
    assert_eq!(json(&mut h, "out"), r#"["message:\"first\""]"#);
    assert_eq!(h.page.worker_stats().engines, 1);
    // The messages of this task do not go to the worker: `terminate` comes before the page runs the worker.
    eval(&mut h, "out.length = 0; for (let i = 0; i < 10; i++) w.postMessage(i); w.terminate(); w.postMessage('after'); w.terminate(); 0");
    assert_eq!(json(&mut h, "out"), "[]");
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn terminate_in_a_message_handler_drops_the_answers_that_wait() {
    // The worker answers each message with three messages. The owner ends the worker at the first answer.
    let mut h = page(&[("/w.js", "onmessage = (e) => { postMessage(e.data); postMessage(e.data + 0.1); postMessage(e.data + 0.2); };")]);
    eval(&mut h, "globalThis.out = []; globalThis.w = new Worker('/w.js'); w.onmessage = (e) => { out.push(e.data); w.terminate(); }; for (let i = 0; i < 5; i++) w.postMessage(i); 0");
    assert_eq!(json(&mut h, "out"), "[0]");
    assert_eq!(h.page.worker_stats().live, 0);
}

#[test]
fn terminate_before_the_script_came_stops_the_load() {
    let mut h = page(&[("/late.js", "postMessage('ran')")]);
    h.net.hold("GET", "http://portal.test/late.js");
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/late.js')); 0")).unwrap();
    h.page.pump();
    assert!(h.page.is_loading());
    h.page.eval("w.terminate(); 0").unwrap();
    h.page.pump();
    assert!(!h.page.is_loading(), "the page stopped the request for the script");
    h.net.release("GET", "http://portal.test/late.js");
    run(&mut h);
    assert_eq!(json(&mut h, "out"), "[]");
    assert_eq!(h.page.worker_stats().started, 0);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn close_ends_the_worker_after_the_current_task() {
    let mut h = page(&[(
        "/w.js",
        "setInterval(() => postMessage('tick'), 10);
         onmessage = (e) => { postMessage('before close'); close(); postMessage('after close'); setTimeout(() => postMessage('timer after close'), 0); Promise.resolve().then(() => postMessage('microtask')); };",
    )]);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); w.postMessage(2); 0"));
    tick(&mut h, 50.0);
    // The task that called `close` ran to its end, and its messages came. No later task of the worker ran.
    assert_eq!(json(&mut h, "out"), r#"["message:\"before close\"","message:\"after close\"","message:\"microtask\""]"#);
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    // The object of the owner does nothing after that.
    assert_eq!(eval(&mut h, "w.postMessage(3); w.terminate(); out.length"), "3");
}

#[test]
fn the_timers_of_a_worker_run_with_the_clock_of_the_page() {
    let mut h = page(&[(
        "/w.js",
        "const t0 = performance.now(); let n = 0;
         const id = setInterval(() => { postMessage(['interval', ++n]); if (n === 3) clearInterval(id); }, 20);
         setTimeout((a, b) => postMessage(['timeout', a + b, Math.round(performance.now() - t0)]), 50, 1, 2);
         const gone = setTimeout(() => postMessage('cleared'), 5); clearTimeout(gone);
         queueMicrotask(() => postMessage('microtask'));",
    )]);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); 0"));
    assert_eq!(json(&mut h, "out"), r#"["message:\"microtask\""]"#);
    for _ in 0..10 {
        tick(&mut h, 10.0);
    }
    assert_eq!(json(&mut h, "out.slice(1)"), r#"["message:[\"interval\",1]","message:[\"interval\",2]","message:[\"timeout\",3,50]","message:[\"interval\",3]"]"#);
    // `Pump::next_timer` has the timers of the workers.
    eval(&mut h, "w.terminate(); globalThis.v = new Worker('data:text/javascript,setTimeout(() => postMessage(1), 500)'); 0");
    let now = gloria::host::Clock::now(&h.clock);
    assert_eq!(h.page.pump().next_timer, Some(now + 500.0));
}

#[test]
fn a_page_has_a_limit_for_its_workers() {
    let mut h = page(&[("/echo.js", ECHO)]);
    eval(&mut h, &format!("{WATCH} globalThis.all = []; for (let i = 0; i < 10; i++) {{ all.push(watch(new Worker('/echo.js'), i + ' ')); all[i].postMessage('m'); }} 0"));
    // The default is 8 workers. The constructor does not throw: the object gets an `error` event.
    assert_eq!(json(&mut h, "out.sort()"), r#"["0 message:\"m\"","1 message:\"m\"","2 message:\"m\"","3 message:\"m\"","4 message:\"m\"","5 message:\"m\"","6 message:\"m\"","7 message:\"m\"","8 error:Event|||0|true","9 error:Event|||0|true"]"#);
    let log = errors(&mut h);
    assert_eq!(log, vec!["The page did not start the worker 'http://portal.test/echo.js'. The page has 8 workers. It makes no more."; 2]);
    assert_eq!(h.page.worker_stats().live, 8);
    // A worker that ended makes room.
    eval(&mut h, "out.length = 0; all[0].terminate(); all[1].terminate(); globalThis.extra = watch(new Worker('/echo.js'), 'new '); extra.postMessage('m'); 0");
    assert_eq!(json(&mut h, "out"), r#"["new message:\"m\""]"#);
    assert_eq!(h.page.worker_stats().live, 7);
    // The host sets the limit. With 0, the page starts no worker.
    h.page.set_worker_limit(0);
    eval(&mut h, "out.length = 0; extra.terminate(); for (const w of all) w.terminate(); watch(new Worker('/echo.js'), 'zero '); 0");
    assert_eq!(json(&mut h, "out"), r#"["zero error:Event|||0|true"]"#);
    h.page.set_worker_limit(1000);
    eval(&mut h, "out.length = 0; globalThis.n = 0; for (let i = 0; i < 70; i++) { const w = new Worker('data:text/javascript,'); w.onerror = () => n++; all.push(w); } 0");
    assert_eq!(json(&mut h, "n"), "6", "the largest limit is 64");
}

#[test]
fn a_worker_makes_a_worker_and_that_one_makes_none() {
    let mut h = page(&[
        ("/outer.js", "const inner = new Worker('/inner.js', { name: 'in' }); inner.onmessage = (e) => postMessage(['from inner', e.data]); inner.onerror = (e) => postMessage(['inner error', e.message]); onmessage = (e) => inner.postMessage(e.data);"),
        (
            "/inner.js",
            "onmessage = (e) => { if (e.data === 'throw') throw new Error('deep'); if (e.data === 'nest') { const w = new Worker('/inner.js'); w.onerror = (x) => postMessage(['third', x instanceof Event, x.message]); return; } postMessage([name, e.data, typeof Worker]); };",
        ),
    ]);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/outer.js')); w.postMessage('hello'); 0"));
    assert_eq!(json(&mut h, "out"), r#"["message:[\"from inner\",[\"in\",\"hello\",\"function\"]]"]"#);
    assert_eq!(h.page.worker_stats().live, 2);
    // A worker of a worker makes no worker.
    eval(&mut h, "out.length = 0; w.postMessage('nest'); 0");
    assert_eq!(json(&mut h, "out"), r#"["message:[\"from inner\",[\"third\",true,null]]"]"#);
    assert_eq!(errors(&mut h), vec!["The page did not start the worker 'http://portal.test/inner.js'. A worker of a worker cannot make a worker."]);
    // An error of the inner worker goes to the outer worker. That worker has a listener that does not cancel the
    // event, so the error goes on to the document.
    eval(&mut h, "out.length = 0; w.postMessage('throw'); 0");
    assert_eq!(json(&mut h, "out"), r#"["message:[\"inner error\",\"Uncaught Error: deep\"]","error:ErrorEvent|Uncaught Error: deep|inner.js|1|true"]"#);
    // The inner worker ends with the outer worker.
    eval(&mut h, "w.terminate(); 0");
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
}

#[test]
fn a_navigation_ends_the_workers_of_the_document() {
    let mut h = empty();
    h.net.respond("GET", "http://portal.test/", ScriptedResponse::html("<!doctype html><body><script>var n = 0; var w = new Worker('/tick.js'); w.onmessage = () => n++; var slow = new Worker('/slow.js');</script>"));
    h.net.respond("GET", "http://portal.test/tick.js", script("setInterval(() => postMessage(1), 10); fetch('/held');"));
    h.net.respond("GET", "http://portal.test/slow.js", script(""));
    h.net.respond("GET", "http://portal.test/next", ScriptedResponse::html("<!doctype html><body>next"));
    h.net.hold("GET", "http://portal.test/held");
    h.net.hold("GET", "http://portal.test/slow.js");
    h.page.navigate("http://portal.test/");
    for _ in 0..5 {
        h.clock.advance(10.0);
        for _ in 0..4 {
            h.page.pump();
        }
    }
    assert!(h.page.eval("n").unwrap().parse::<u32>().unwrap() >= 3);
    assert_eq!(h.page.worker_stats().live, 2);
    assert!(h.page.is_loading(), "a request of a worker is open");
    h.page.navigate("http://portal.test/next");
    tick(&mut h, 100.0);
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    assert!(!h.page.is_loading(), "the page stopped the requests of the workers");
    assert_eq!(h.page.eval("typeof w + document.body.textContent").unwrap(), "undefinednext");
    // The script of the worker that loaded late does not start in the new document.
    h.net.release("GET", "http://portal.test/slow.js");
    tick(&mut h, 100.0);
    assert_eq!(h.page.worker_stats().started, 1);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_frame_has_workers_and_they_end_with_the_frame() {
    let mut h = empty();
    h.net.respond("GET", "http://portal.test/", ScriptedResponse::html("<!doctype html><body><iframe id=f src='/frame'></iframe><script>var got = []; addEventListener('message', (e) => got.push(e.data));</script>"));
    h.net.respond(
        "GET",
        "http://portal.test/frame",
        ScriptedResponse::html("<!doctype html><body><script>var w = new Worker('w.js'); w.onmessage = (e) => { document.body.append(e.data[0]); parent.postMessage(e.data, '*'); }; w.postMessage(21);</script>"),
    );
    h.net.respond("GET", "http://portal.test/w.js", script("onmessage = (e) => postMessage([e.data * 2, location.href, origin]); setInterval(() => postMessage(['tick']), 10);"));
    h.page.navigate("http://portal.test/");
    tick(&mut h, 1.0);
    assert_eq!(json(&mut h, "got"), r#"[[42,"http://portal.test/w.js","http://portal.test"]]"#);
    assert_eq!(h.page.eval_in_frame(0, "document.body.lastChild.textContent").unwrap(), "42");
    // The request for the script has the document of the frame as its referrer.
    let request = h.net.take_requests().into_iter().find(|r| r.url.ends_with("/w.js")).unwrap();
    assert!(request.headers.iter().any(|(n, v)| n == "Referer" && v == "http://portal.test/frame"), "{:?}", request.headers);
    assert_eq!(h.page.worker_stats().live, 1);
    // The frame shows another document: the worker of the old document ends.
    h.net.respond("GET", "http://portal.test/other", ScriptedResponse::html("<!doctype html><body>other"));
    eval(&mut h, "got.length = 0; document.getElementById('f').src = '/other'; 0");
    tick(&mut h, 50.0);
    assert_eq!(h.page.worker_stats().live, 0);
    assert_eq!(json(&mut h, "got"), "[]");
    // A worker of a frame ends when a script removes the frame.
    eval(&mut h, "document.getElementById('f').src = '/frame'; 0");
    tick(&mut h, 1.0);
    assert_eq!(h.page.worker_stats().live, 1);
    eval(&mut h, "document.getElementById('f').remove(); got.length = 0; 0");
    tick(&mut h, 50.0);
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    assert_eq!(json(&mut h, "got"), "[]");
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

fn collect(h: &mut Harness) {
    h.page.gc();
    run(h);
    h.page.gc();
    run(h);
}

#[test]
fn the_gc_frees_a_worker_that_no_script_can_reach_and_that_has_no_work() {
    let mut h = page(&[("/echo.js", ECHO)]);
    // The worker has a listener, and no script has the object. The worker has no work: no message can come.
    eval(&mut h, "globalThis.n = 0; (() => { const w = new Worker('/echo.js'); w.onmessage = () => n++; w.postMessage(1); })(); 0");
    assert_eq!(json(&mut h, "n"), "1");
    assert_eq!(h.page.worker_stats().started, 1);
    collect(&mut h);
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    // A worker that a script can reach stays.
    eval(&mut h, "globalThis.kept = new Worker('/echo.js'); kept.onmessage = () => n++; 0");
    collect(&mut h);
    assert_eq!(h.page.worker_stats().engines, 1);
    eval(&mut h, "kept.postMessage(1); 0");
    assert_eq!(json(&mut h, "n"), "2");
}

/// A worker without a timer, a request, or a message can have work in a list of the page: no collection between the calls
/// of `pump` frees it.
#[test]
fn the_gc_keeps_a_worker_with_work_of_the_page() {
    for (name, code) in [
        ("violation", "addEventListener('securitypolicyviolation', (e) => postMessage(e.blockedURI)); fetch('/r').catch(() => {});"),
        ("task", "scheduler.postTask(() => scheduler.postTask(() => postMessage('done')));"),
        ("digest", "crypto.subtle.digest('SHA-256', new Uint8Array(4)).then((b) => postMessage(b.byteLength));"),
        ("storage", "navigator.storage.estimate().then((e) => postMessage(typeof e.usage));"),
        ("lock", "navigator.locks.request('a', () => postMessage('granted'));"),
        ("database", "indexedDB.open('a').onsuccess = () => postMessage('open');"),
        ("channel", "const c = new MessageChannel(); c.port1.onmessage = () => postMessage('port'); c.port2.postMessage(1);"),
        ("bitmap", "createImageBitmap(new ImageData(2, 2)).then((b) => postMessage(b.width));"),
        ("stream", "new Response(new Blob(['ab']).stream().pipeThrough(new CompressionStream('gzip'))).arrayBuffer().then((b) => postMessage(b.byteLength > 2));"),
    ] {
        let mut h = empty();
        h.net.respond("GET", "https://portal.test/w.js", script(code).header("Content-Security-Policy", "connect-src 'none'"));
        h.page.load_html("<!doctype html>", "https://portal.test/");
        h.page.eval("globalThis.got = []; (() => { new Worker('/w.js').onmessage = (e) => got.push(e.data); })(); 0").unwrap();
        for _ in 0..20 {
            h.page.gc();
            h.page.pump();
            h.clock.advance(1.0);
        }
        assert_eq!(h.page.eval("got.length").as_deref(), Ok("1"), "{name}: {:?}", h.page.eval("JSON.stringify(got)"));
    }
}

#[test]
fn the_gc_keeps_a_worker_that_can_send_a_message() {
    let mut h = page(&[("/tick.js", TICK), ("/fetch.js", "fetch('/held').then((r) => r.text()).then((t) => postMessage(t));"), ("/outer.js", "const w = new Worker('/tick.js'); w.onmessage = (e) => postMessage(e.data);")]);
    h.net.respond("GET", "http://portal.test/held", ScriptedResponse::new(200, "text/plain", b"the answer"));
    h.net.hold("GET", "http://portal.test/held");
    h.net.hold("GET", "http://portal.test/late.js");
    h.net.respond("GET", "http://portal.test/late.js", script("postMessage('late')"));
    // No script has one of the objects. Each worker can send a message: a timer, a request, a worker of its own,
    // and a script that loads.
    h.page.eval("globalThis.out = []; for (const name of ['tick', 'fetch', 'outer', 'late']) new Worker('/' + name + '.js').onmessage = (e) => out.push(name + ' ' + e.data); 0").unwrap();
    for _ in 0..2 {
        h.page.gc();
        h.clock.advance(5.0);
        for _ in 0..8 {
            h.page.pump();
        }
    }
    assert_eq!(h.page.worker_stats().live, 5);
    h.net.release("GET", "http://portal.test/held");
    h.net.release("GET", "http://portal.test/late.js");
    tick(&mut h, 10.0);
    tick(&mut h, 10.0);
    assert_eq!(json(&mut h, "out.sort()"), r#"["fetch the answer","late late","outer 1","outer 2","tick 1","tick 2"]"#);
    // The workers that have no work after that go away: the one with the request, and the one that loaded late.
    collect(&mut h);
    assert_eq!(h.page.worker_stats().live, 3);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn many_workers_that_come_and_go_leave_nothing() {
    let mut h = page(&[("/echo.js", ECHO)]);
    eval(&mut h, "globalThis.n = 0; 0");
    for round in 0..6 {
        eval(&mut h, "for (let i = 0; i < 4; i++) { const w = new Worker('/echo.js'); w.onmessage = (e) => { n += e.data; w.terminate(); }; w.postMessage(1); } 0");
        assert_eq!(h.page.worker_stats().live, 0, "round {round}");
    }
    assert_eq!(json(&mut h, "n"), "24");
    assert_eq!(h.page.worker_stats().started, 24);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}
