//! The harness of the tests of workers: a page at `http://portal.test/` with a scripted network, and the
//! functions that run the page until its workers have no work.

#![allow(dead_code)]

pub use crate::common::{harness, Harness, ORIGIN};
use gloria::host::{Clock, ScriptedResponse};

/// A response with a script.
pub fn script(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/javascript", body.as_bytes())
}

/// A page with an empty document. The network has the scripts of `files`: the path and the text.
pub fn page(files: &[(&str, &str)]) -> Harness {
    let h = harness("<!doctype html><title>t</title><body></body>");
    for (path, body) in files {
        h.net.respond("GET", &format!("{ORIGIN}{path}"), script(body));
    }
    h.net.take_requests();
    h
}

/// Pumps the page until no request is open, no task of a worker waits, and the display list is current.
pub fn run(h: &mut Harness) {
    for _ in 0..200 {
        let pump = h.page.pump();
        let due = pump.next_timer.is_some_and(|t| t <= h.clock.now());
        if !pump.loading && !pump.needs_paint && !due {
            return;
        }
    }
    panic!("the page did not come to rest");
}

/// Runs a script of the page and then the page. The result is the value of the script as text.
pub fn eval(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    run(h);
    out
}

/// The JSON text of a value of the page.
pub fn json(h: &mut Harness, expression: &str) -> String {
    h.page.eval(&format!("JSON.stringify({expression})")).unwrap_or_else(|e| panic!("{expression}: {e}"))
}

/// The lines of the console log that are errors.
pub fn errors(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().filter(|l| l.level == gloria::page::LogLevel::Error).map(|l| l.text).collect()
}

/// The script errors that the host got: the message, the URL, and the line.
pub fn script_errors(h: &mut Harness) -> Vec<(String, String, Option<u32>)> {
    h.page
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            gloria::navigate::PageEvent::ScriptError { message, url, line, .. } => Some((message, url, line)),
            _ => None,
        })
        .collect()
}

/// A script for a page: `watch(w)` records each event of a worker in `out`.
pub const WATCH: &str = "globalThis.out = []; globalThis.watch = (w, tag = '') => {
  w.onmessage = (e) => out.push(tag + 'message:' + JSON.stringify(e.data));
  w.onmessageerror = () => out.push(tag + 'messageerror');
  w.onerror = (e) => { out.push(tag + 'error:' + [e instanceof ErrorEvent ? 'ErrorEvent' : 'Event', e.message || '', (e.filename || '').split('/').pop(), e.lineno || 0, e.cancelable].join('|')); };
  return w; };";

/// The script of a worker that evaluates the text of each message and answers with the result, or with the
/// name and the message of the error.
pub const EVAL: &str = "onmessage = async (e) => { try { postMessage(await (0, eval)(e.data)); } catch (x) { postMessage('throws ' + (x && x.name) + ': ' + (x && x.message)); } };";

/// Starts a worker with the script `EVAL` from `/eval.js` as the global `w` of the page.
pub fn eval_worker(files: &[(&str, &str)]) -> Harness {
    let mut h = page(files);
    h.net.respond("GET", &format!("{ORIGIN}/eval.js"), script(EVAL));
    eval(&mut h, "globalThis.answer = undefined; globalThis.w = new Worker('/eval.js'); w.onmessage = (e) => { answer = e.data; }; 0");
    h.net.take_requests();
    h
}

/// Evaluates an expression in the worker `w`. The result is the JSON text of the answer.
pub fn ask(h: &mut Harness, code: &str) -> String {
    h.page.eval("answer = 'no answer'; 0").unwrap();
    let call = format!("w.postMessage({}); 0", quote(code));
    h.page.eval(&call).unwrap_or_else(|e| panic!("{code}: {e}"));
    run(h);
    json(h, "answer")
}

/// A string literal of JavaScript.
pub fn quote(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        match c {
            '\'' => out.push_str("\\'"),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}
