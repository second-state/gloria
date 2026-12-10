//! The positions of script errors: the lines of a document, `window.onerror`, `ErrorEvent`, `error.stack`,
//! the console log, and `PageEvent::ScriptError`.

mod common;

use common::{Harness, ORIGIN};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::page::{LogEntry, LogLevel};
use gloria_js::SourcePos;

fn load(html: &str, files: &[(&str, &str)]) -> Harness {
    let mut h = common::empty();
    h.net.respond("GET", &format!("{ORIGIN}/page"), ScriptedResponse::html(html));
    for (name, text) in files {
        h.net.respond("GET", &format!("{ORIGIN}/{name}"), ScriptedResponse::new(200, "text/javascript", text.as_bytes()));
    }
    h.page.navigate(&format!("{ORIGIN}/page"));
    h.settle();
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The script errors that the host got: the message, the file name of the URL, the line, and the column.
fn errors(h: &mut Harness) -> Vec<(String, String, Option<u32>, Option<u32>)> {
    h.page
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            PageEvent::ScriptError { message, url, line, column, .. } => Some((message, url.rsplit('/').next().unwrap_or("").to_string(), line, column)),
            _ => None,
        })
        .collect()
}

fn pos(file: &str, line: u32, column: u32) -> Option<SourcePos> {
    Some(SourcePos { file: format!("{ORIGIN}/{file}"), line, column })
}

#[test]
fn an_inline_script_reports_the_line_of_the_document() {
    let html = "<!doctype html>
<html>
<body>
<script>
  var a = 1;
  a.b.c;
</script>
<p>text</p>
<script>var x = 1;
function f() { return ; }
var y = ;
</script>
<script>null.q</script>
</body>
</html>";
    let mut h = load(html, &[]);
    assert_eq!(
        errors(&mut h),
        [
            ("Uncaught TypeError: Cannot read properties of undefined (reading 'c')".to_string(), "page".to_string(), Some(6), Some(7)),
            ("Uncaught SyntaxError: unexpected `;`".to_string(), "page".to_string(), Some(11), Some(9)),
            ("Uncaught TypeError: Cannot read properties of null (reading 'q')".to_string(), "page".to_string(), Some(13), Some(6)),
        ]
    );
}

#[test]
fn onerror_and_the_error_event_get_the_position() {
    let html = "<!doctype html><body>
<script>
var seen = [];
window.onerror = function (message, source, lineno, colno, error) {
  seen.push([message, source.split('/').pop(), lineno, colno, error instanceof TypeError, error.stack.split('\\n').length]);
};
addEventListener('error', function (e) { seen.push([e.filename.split('/').pop(), e.lineno, e.colno, e.error === lastError]); });
var lastError;
</script>
<script src='lib.js'></script>
<script>
function start() {
  helper(null);
}
try { start(); } catch (e) { lastError = e; throw e; }
</script>";
    let lib = "function helper(o) {\n  return o.missing;\n}\n";
    let mut h = load(html, &[("lib.js", lib)]);
    assert_eq!(
        eval(&mut h, "return seen;"),
        r#"[["Uncaught TypeError: Cannot read properties of null (reading 'missing')","lib.js",2,12,true,4],["lib.js",2,12,true]]"#
    );
    assert_eq!(
        eval(&mut h, "return lastError.stack.split('\\n').slice(1).map((l) => l.replace('http://portal.test/', ''));"),
        r#"["    at helper (lib.js:2:12)","    at start (page:13:9)","    at page:15:12"]"#
    );
    // No handler canceled the event: the host gets the error with the stack.
    let events = h.page.take_events();
    let Some(PageEvent::ScriptError { url, line, column, stack, .. }) = events.into_iter().find(|e| matches!(e, PageEvent::ScriptError { .. })) else { panic!() };
    assert_eq!((url, line, column), (format!("{ORIGIN}/lib.js"), Some(2), Some(12)));
    assert!(stack.unwrap().starts_with("TypeError: Cannot read properties of null (reading 'missing')\n    at helper (http://portal.test/lib.js:2:12)\n"));
}

#[test]
fn an_event_handler_attribute_reports_the_line_of_its_element() {
    let html = "<!doctype html>
<body>
<p>one</p>
<button id=a
   onclick='missingFunction(1)'>a</button>
<button id=b onclick='var x = 1;
  null.y'>b</button>
<button id=c onclick='this is not a script'>c</button>
</body>";
    let mut h = load(html, &[]);
    assert_eq!(errors(&mut h), []);
    h.click_id("a");
    h.settle();
    let got = errors(&mut h);
    // html5ever gives the line of the end of the start tag.
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].0.as_str(), got[0].1.as_str(), got[0].2), ("Uncaught ReferenceError: missingFunction is not defined", "page", Some(5)));
    h.click_id("b");
    h.settle();
    let got = errors(&mut h);
    assert_eq!((got[0].0.as_str(), got[0].2), ("Uncaught TypeError: Cannot read properties of null (reading 'y')", Some(8)));
    h.click_id("c");
    h.settle();
    let got = errors(&mut h);
    assert_eq!(got.len(), 1);
    assert!(got[0].0.starts_with("Uncaught SyntaxError"), "{got:?}");
    assert_eq!(got[0].2, Some(8));
}

#[test]
fn a_rejection_without_a_handler_has_the_position_of_the_error() {
    let html = "<!doctype html><body><script>
var seen = [];
addEventListener('unhandledrejection', function (e) { seen.push([e.reason instanceof Error, String(e.reason.stack).split('\\n')[1]]); });
async function load() {
  await null;
  throw new RangeError('late');
}
load();
Promise.reject('text');
</script>";
    let mut h = load(html, &[]);
    assert_eq!(eval(&mut h, "return seen;"), r#"[[false,null],[true,"    at load (http://portal.test/page:6:13)"]]"#);
    assert_eq!(
        errors(&mut h),
        [
            ("Uncaught (in promise) text".to_string(), "page".to_string(), None, None),
            ("Uncaught (in promise) RangeError: late".to_string(), "page".to_string(), Some(6), Some(13)),
        ]
    );
}

#[test]
fn the_console_log_has_the_position_of_the_call() {
    let html = "<!doctype html><body><script>
console.log('one');
function f() {
  console.error('two', new Error('inner'));
  console.trace('three');
}
f();
</script>";
    let mut h = load(html, &[]);
    let log: Vec<LogEntry> = h.page.take_log();
    assert_eq!((log[0].level, log[0].text.as_str(), log[0].pos.clone()), (LogLevel::Log, "one", pos("page", 2, 12)));
    assert_eq!(log[1].pos, pos("page", 4, 16));
    assert_eq!(log[1].text, "two Error: inner\n    at f (http://portal.test/page:4:28)\n    at http://portal.test/page:7:2");
    assert_eq!(log[2].text, "Trace: three\n    at f (http://portal.test/page:5:16)\n    at http://portal.test/page:7:2");
}

#[test]
fn a_module_script_and_a_timer_report_their_lines() {
    let html = "<!doctype html><body>
<script type=module>
import { run } from './m.js';
run();
</script>
<script>
setTimeout(function later() {
  undefinedName;
}, 0);
</script>";
    let mut h = load(html, &[("m.js", "export function run() {\n  null.x;\n}\n")]);
    // The error of a module rejects the promise of its evaluation.
    assert_eq!(
        errors(&mut h),
        [
            ("Uncaught (in promise) TypeError: Cannot read properties of null (reading 'x')".to_string(), "m.js".to_string(), Some(2), Some(8)),
            ("Uncaught ReferenceError: undefinedName is not defined".to_string(), "page".to_string(), Some(8), Some(3)),
        ]
    );
}
