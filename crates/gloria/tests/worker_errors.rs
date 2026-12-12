//! The errors of a dedicated worker: a script that does not load, a syntax error, an error that no script of the
//! worker handles, and a task that is longer than its budget.

mod common;
mod workers;

use gloria::host::ScriptedResponse;
use workers::{errors, eval, json, page, run, script_errors, WATCH};

#[test]
fn a_script_that_does_not_load_gives_an_error_event() {
    let mut h = page(&[("/ok.js", "postMessage('ok')")]);
    h.net.respond("GET", "http://portal.test/html.js", ScriptedResponse::new(200, "text/html", b"postMessage('html')"));
    h.net.respond("GET", "http://portal.test/none.js", ScriptedResponse::new(200, "", b"postMessage('none')"));
    h.net.respond("GET", "http://portal.test/missing.js", ScriptedResponse::new(404, "text/javascript", b"postMessage('404')"));
    h.net.respond("GET", "http://portal.test/down.js", ScriptedResponse::error("the server does not answer"));
    h.net.respond("GET", "http://portal.test/away.js", ScriptedResponse::redirect(302, "http://other.test/w.js"));
    h.net.respond("GET", "http://other.test/w.js", workers::script("postMessage('other origin')"));
    h.net.respond("GET", "http://portal.test/moved.js", ScriptedResponse::redirect(302, "/ok.js"));
    eval(&mut h, &format!("{WATCH} for (const name of ['html', 'none', 'missing', 'down', 'away', 'moved']) watch(new Worker('/' + name + '.js'), name + ' '); 0"));
    // The event is a plain event that a listener can cancel. A redirect to the same origin is not an error.
    assert_eq!(json(&mut h, "out.sort()"), r#"["away error:Event|||0|true","down error:Event|||0|true","html error:Event|||0|true","missing error:Event|||0|true","moved message:\"ok\"","none error:Event|||0|true"]"#);
    let log = errors(&mut h);
    assert_eq!(log.len(), 5, "{log:?}");
    assert!(log.iter().any(|l| l.contains("html.js") && l.contains("'text/html' is not a JavaScript MIME type")), "{log:?}");
    assert!(log.iter().any(|l| l.contains("missing.js") && l.contains("404")), "{log:?}");
    // No script of a response that is not a script ran, and the page made an engine only for the script that loaded.
    assert_eq!(h.page.worker_stats().started, 1);
    // A worker that did not start takes messages and does nothing with them.
    assert_eq!(eval(&mut h, "const w = new Worker('/missing.js'); w.onerror = (e) => e.preventDefault(); w.postMessage(1); w.terminate(); 'done'"), "done");
}

#[test]
fn the_constructor_throws_for_a_bad_url_and_for_another_origin() {
    let mut h = page(&[]);
    let facts = eval(
        &mut h,
        "JSON.stringify([() => new Worker('http://other.test/w.js'), () => new Worker('https://portal.test/w.js'), () => new Worker('http://portal.test:81/w.js'),
           () => new Worker('http://['), () => new Worker(), () => Worker('/w.js'), () => new Worker('/w.js', { type: 'shared' }), () => new Worker('/w.js', { credentials: 'all' }),
           () => new Worker('javascript:postMessage(1)'), () => new Worker('about:blank'), () => new Worker('file:///etc/passwd')]
           .map((f) => { try { f(); return 'made'; } catch (e) { return e.name; } }))",
    );
    assert_eq!(facts, r#"["SecurityError","SecurityError","SecurityError","SyntaxError","TypeError","TypeError","TypeError","TypeError","SecurityError","SecurityError","SecurityError"]"#);
    assert!(h.net.take_requests().is_empty(), "the page sent no request");
    assert_eq!(h.page.worker_stats().live, 0);
}

#[test]
fn a_syntax_error_in_the_script_goes_to_the_owner() {
    let mut h = page(&[("/bad.js", "postMessage('before');\nlet x = ;\n")]);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/bad.js')); 0"));
    assert_eq!(json(&mut h, "out"), r#"["error:ErrorEvent|Uncaught SyntaxError: unexpected `;`|bad.js|2|true"]"#);
    // No listener canceled the event: the host gets the error with the URL of the script of the worker.
    assert_eq!(script_errors(&mut h), vec![("Uncaught SyntaxError: unexpected `;`".to_string(), "http://portal.test/bad.js".to_string(), Some(2))]);
    assert_eq!(errors(&mut h).len(), 1);
}

#[test]
fn an_error_that_the_worker_does_not_handle_goes_to_the_owner() {
    let mut h = page(&[(
        "/w.js",
        "onmessage = (e) => {\n  if (e.data === 'throw') throw new RangeError('too far');\n  if (e.data === 'reject') Promise.reject(new TypeError('no handler'));\n  if (e.data === 'timer') setTimeout(() => { null.x; }, 0);\n  postMessage('still here');\n};",
    )]);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage('throw'); 0"));
    assert_eq!(json(&mut h, "out"), r#"["error:ErrorEvent|Uncaught RangeError: too far|w.js|2|true"]"#);
    assert_eq!(script_errors(&mut h), vec![("Uncaught RangeError: too far".to_string(), "http://portal.test/w.js".to_string(), Some(2))]);
    assert_eq!(errors(&mut h), vec!["Uncaught RangeError: too far (http://portal.test/w.js:2:37)".to_string()]);
    // A listener of the owner that cancels the event stops the report to the host. The worker runs its next task.
    eval(&mut h, "out.length = 0; w.addEventListener('error', (e) => e.preventDefault()); w.postMessage('reject'); w.postMessage('timer'); w.postMessage('ok'); 0");
    assert_eq!(
        json(&mut h, "out.sort()"),
        r#"["error:ErrorEvent|Uncaught (in promise) TypeError: no handler|w.js|3|true","error:ErrorEvent|Uncaught TypeError: Cannot read properties of null (reading 'x')|w.js|4|true","message:\"still here\"","message:\"still here\"","message:\"still here\""]"#
    );
    assert_eq!(script_errors(&mut h), Vec::new());
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn an_error_that_the_worker_handles_stays_in_the_worker() {
    let mut h = page(&[(
        "/w.js",
        "self.onerror = (message, file, line, column, error) => { postMessage(['onerror', message, file.split('/').pop(), line, error instanceof RangeError]); return true; };
         addEventListener('unhandledrejection', (e) => { postMessage(['rejection', String(e.reason)]); e.preventDefault(); });
         onmessage = (e) => { if (e.data === 1) throw new RangeError('mine'); Promise.reject('r'); };",
    )]);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage(1); w.postMessage(2); 0"));
    assert_eq!(json(&mut h, "out"), r#"["message:[\"onerror\",\"Uncaught RangeError: mine\",\"w.js\",3,true]","message:[\"rejection\",\"r\"]"]"#);
    assert_eq!(script_errors(&mut h), Vec::new());
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_task_that_is_longer_than_its_budget_ends_with_an_error() {
    let mut h = page(&[("/w.js", "let n = 0; setInterval(() => { n++; }, 10); onmessage = (e) => { if (e.data === 'spin') for (;;) {} postMessage(['alive', n > 0]); };")]);
    h.page.set_step_budget(200_000);
    // The task of a message runs in slices: its limit is the budget of a task of a worker.
    h.page.set_worker_budget(50_000, 200_000);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); w.postMessage('spin'); w.postMessage('next'); 0"));
    h.clock.advance(50.0);
    run(&mut h);
    eval(&mut h, "w.postMessage('last'); 0");
    // The page stopped the task. The worker lives: it runs the tasks that come after, and its timers run.
    assert_eq!(
        json(&mut h, "out"),
        r#"["error:ErrorEvent|A task of the worker used more steps than the budget of a task. The page stopped the task.|w.js|0|true","message:[\"alive\",false]","message:[\"alive\",true]"]"#
    );
    assert_eq!(script_errors(&mut h).len(), 1);
    // A script of the page runs after that: the long task of the worker did not stop the page.
    assert_eq!(eval(&mut h, "1 + 1"), "2");
    // The first script of a worker has the same budget.
    h.net.respond("GET", "http://portal.test/spin.js", workers::script("onmessage = () => postMessage('after the spin'); for (;;) {}"));
    eval(&mut h, "out.length = 0; globalThis.s = watch(new Worker('/spin.js')); s.postMessage(1); 0");
    assert_eq!(json(&mut h, "out.map((x) => x.split('|')[0].split(' ').slice(0, 3).join(' '))"), r#"["error:ErrorEvent","message:\"after the spin\""]"#);
}

#[test]
fn the_step_budget_of_a_worker_is_not_the_budget_of_the_page() {
    // Many tasks of a worker, each one below the budget, do not end a task of the page, and the other way round.
    let mut h = page(&[("/w.js", "onmessage = (e) => { let s = 0; for (let i = 0; i < 20000; i++) s += i; postMessage(s); };")]);
    h.page.set_step_budget(2_000_000);
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/w.js')); for (let i = 0; i < 40; i++) w.postMessage(i); let s = 0; for (let i = 0; i < 20000; i++) s += i; 0"));
    assert_eq!(json(&mut h, "[out.length, out[39]]"), r#"[40,"message:199990000"]"#);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}
