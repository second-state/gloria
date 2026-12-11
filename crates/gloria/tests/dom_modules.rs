//! The files of modules come through the event loop of the page: the request of a module has the cookies and the
//! `Referer` header, it follows redirects, and a file of another origin needs the permission of its server.

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::{Request, ScriptedResponse};
use gloria::navigate::PageEvent;
use gloria::page::LogLevel;

fn log(h: &mut Harness) -> Vec<String> {
    h.page.take_log().into_iter().map(|e| format!("{}{}", if e.level == LogLevel::Error { "ERROR " } else { "" }, e.text)).collect()
}

fn js(text: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/javascript", text.as_bytes())
}

fn url(path: &str) -> String {
    format!("{ORIGIN}{path}")
}

fn header(request: &Request, name: &str) -> String {
    request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()).unwrap_or_default()
}

fn page(h: &mut Harness, body: &str) {
    h.net.respond("GET", &url("/page"), ScriptedResponse::html(&format!("<!doctype html><body>{body}</body>")).header("Set-Cookie", "sid=7; Path=/"));
    h.page.navigate(&url("/page"));
}

#[test]
fn the_request_of_a_module_has_cookies_and_follows_a_redirect() {
    let mut h = empty();
    h.net.respond("GET", &url("/js/main.js"), js("import { name } from './old/a.js'; console.log('main', name);"));
    // The redirect changes the directory. The import of `a.js` is relative to the URL after the redirect.
    h.net.respond("GET", &url("/js/old/a.js"), ScriptedResponse::redirect(302, "/lib/v2/a.js"));
    h.net.respond("GET", &url("/lib/v2/a.js"), js("import { b } from './b.js'; export const name = 'a+' + b + ' ' + import.meta.url;"));
    h.net.respond("GET", &url("/lib/v2/b.js"), js("export const b = 'b';"));
    page(&mut h, "<script type=module src='/js/main.js'></script>");
    h.settle();
    assert_eq!(log(&mut h), [format!("main a+b {ORIGIN}/lib/v2/a.js")]);
    let requests = h.net.take_requests();
    let paths: Vec<&str> = requests.iter().map(|r| r.url.trim_start_matches(ORIGIN)).collect();
    assert_eq!(paths, ["/page", "/js/main.js", "/js/old/a.js", "/lib/v2/a.js", "/lib/v2/b.js"]);
    for r in &requests[1..] {
        assert_eq!(header(r, "Cookie"), "sid=7", "{}", r.url);
        assert_eq!(header(r, "Referer"), url("/page"), "{}", r.url);
    }
}

#[test]
fn the_files_of_a_graph_load_at_the_same_time_and_the_scripts_keep_their_order() {
    let mut h = empty();
    h.net.respond("GET", &url("/main.js"), js("import './a.js'; import './b.js'; import './c.js'; console.log('main');"));
    h.net.respond("GET", &url("/a.js"), js("import './deep.js'; console.log('a');"));
    h.net.respond("GET", &url("/b.js"), js("console.log('b');"));
    h.net.respond("GET", &url("/c.js"), js("console.log('c');"));
    h.net.respond("GET", &url("/deep.js"), js("console.log('deep');"));
    h.net.respond("GET", &url("/defer.js"), js("console.log('deferred classic script');"));
    page(
        &mut h,
        "<script>addEventListener('DOMContentLoaded', () => console.log('DOMContentLoaded')); addEventListener('load', () => console.log('load'));</script>
         <script type=module src='/main.js'></script>
         <script defer src='/defer.js'></script>
         <script type=module>console.log('inline module');</script>",
    );
    // One pump starts the requests of the three imports of `main.js` before a response of them comes.
    let mut seen = Vec::new();
    for _ in 0..12 {
        h.page.pump();
        let batch: Vec<String> = h.net.take_requests().iter().map(|r| r.url.trim_start_matches(ORIGIN).to_string()).collect();
        if !batch.is_empty() {
            seen.push(batch.join(" "));
        }
    }
    assert!(seen.iter().any(|b| b.contains("/a.js /b.js /c.js")), "{seen:?}");
    // The deferred scripts run in the order of the document, after each file of the module is there.
    assert_eq!(log(&mut h), ["deep", "a", "b", "c", "main", "deferred classic script", "inline module", "DOMContentLoaded", "load"]);
}

#[test]
fn a_module_of_another_origin_needs_the_permission_of_its_server() {
    let mut h = empty();
    h.net.respond("GET", "http://cdn.test/open.js", js("export const v = 'open';").header("Access-Control-Allow-Origin", "*"));
    h.net.respond("GET", "http://cdn.test/mine.js", js("export const v = 'mine';").header("Access-Control-Allow-Origin", ORIGIN));
    h.net.respond("GET", "http://cdn.test/closed.js", js("export const v = 'closed';"));
    h.net.respond("GET", "http://cdn.test/other.js", js("export const v = 'other';").header("Access-Control-Allow-Origin", "http://else.test"));
    h.net.respond("GET", &url("/away.js"), ScriptedResponse::redirect(302, "http://cdn.test/closed.js"));
    page(
        &mut h,
        "<script type=module>
           for (const u of ['http://cdn.test/open.js', 'http://cdn.test/mine.js', 'http://cdn.test/closed.js', 'http://cdn.test/other.js', '/away.js']) {
             try { console.log((await import(u)).v); } catch (e) { console.log('refused', e.name); }
           }
         </script>
         <script type=module>import { v } from 'http://cdn.test/closed.js'; console.log('must not run', v);</script>",
    );
    h.settle();
    let lines: Vec<String> = log(&mut h).into_iter().filter(|l| !l.starts_with("ERROR")).collect();
    assert_eq!(lines[..5], ["open", "mine", "refused TypeError", "refused TypeError", "refused TypeError"]);
    // The static import that fails is an error of the script: the host gets the event.
    let errors: Vec<String> = h.page.take_events().into_iter().filter_map(|e| if let PageEvent::ScriptError { message, .. } = e { Some(message) } else { None }).collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].starts_with("Uncaught TypeError: Cannot load the module 'http://cdn.test/closed.js'"), "{errors:?}");
    // The requests to the other origin have no cookie of this origin.
    for r in h.net.take_requests().iter().filter(|r| r.url.starts_with("http://cdn.test/")) {
        assert_eq!(header(r, "Cookie"), "", "{}", r.url);
    }
}

#[test]
fn a_dynamic_import_in_a_timer_loads_after_the_document_is_complete() {
    let mut h = empty();
    h.net.respond("GET", &url("/late.js"), js("import './dep.js'; export default 'late';"));
    h.net.respond("GET", &url("/dep.js"), js("console.log('dep');"));
    page(
        &mut h,
        "<button id=b onclick=\"import('/late.js').then((m) => console.log(m.default), (e) => console.log('failed', e.message))\">go</button>
         <script>addEventListener('load', () => console.log('load'));</script>",
    );
    h.settle();
    assert_eq!(log(&mut h), ["load"]);
    h.page.eval("document.getElementById('b').click()").unwrap();
    h.settle();
    assert_eq!(log(&mut h), ["dep", "late"]);
    // The module map has the file: a second import makes no request.
    h.net.take_requests();
    h.page.eval("import('/late.js').then((m) => console.log('again', m.default))").unwrap();
    h.settle();
    assert_eq!(log(&mut h), ["again late"]);
    assert!(h.net.take_requests().is_empty());
}

#[test]
fn a_module_with_a_syntax_error_and_a_missing_file_report_errors() {
    let mut h = empty();
    h.net.respond("GET", &url("/bad.js"), js("export const = 1;"));
    page(
        &mut h,
        "<script>addEventListener('error', (e) => console.log('onerror', e.message, e.filename.replace(location.origin, ''), e.lineno));</script>
         <script type=module>import './bad.js';</script>
         <script type=module>import './none.js';</script>
         <script type=module>console.log('the next module runs');</script>",
    );
    h.settle();
    let lines = log(&mut h);
    assert!(lines[0].starts_with("onerror Uncaught SyntaxError:") && lines[0].ends_with("/bad.js 1"), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("onerror Uncaught TypeError: Cannot load the module './none.js'")), "{lines:?}");
    assert_eq!(lines.last().unwrap(), "the next module runs");
}

#[test]
fn an_import_map_gives_the_url_of_a_specifier() {
    let mut h = empty();
    h.net.respond("GET", &url("/lib/app-1.js"), js("import { part } from 'kit/part.js'; export const name = 'app ' + part;"));
    h.net.respond("GET", &url("/kit-2/part.js"), js("export const part = 'part';"));
    h.net.respond("GET", &url("/new/x.js"), js("export const x = 'new x';"));
    page(
        &mut h,
        r#"<script type="importmap">{ "imports": { "app": "/lib/app-1.js", "kit/": "/kit-2/", "/old/x.js": "/new/x.js", "bad": 5 }, "scopes": {} }</script>
           <script type=module>
             import { name } from 'app';
             import { x } from '/old/x.js';
             console.log(name, x);
           </script>"#,
    );
    h.settle();
    assert_eq!(log(&mut h), ["not implemented: `scopes` of an import map", "app part new x"]);
}

#[test]
fn an_import_map_that_is_not_json_is_an_error_in_the_log() {
    let mut h = empty();
    page(&mut h, r#"<script type="importmap">{ imports </script><script>console.log('next');</script>"#);
    h.settle();
    let lines = log(&mut h);
    assert!(lines[0].starts_with("ERROR uncaught SyntaxError"), "{lines:?}");
    assert_eq!(lines[1], "next");
}
