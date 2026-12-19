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
        r#"<script type="importmap">{ "imports": { "app": "/lib/app-1.js", "kit/": "/kit-2/", "/old/x.js": "/new/x.js", "bad": 5 }, "integrity": {} }</script>
           <script type=module>
             import { name } from 'app';
             import { x } from '/old/x.js';
             console.log(name, x);
           </script>"#,
    );
    h.settle();
    assert_eq!(log(&mut h), ["not implemented: `integrity` of an import map", "app part new x"]);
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

/// A module script that logs the result of an expression, or the error that it throws.
const TRY: &str = "const t = (f) => { try { return f(); } catch (e) { return e.constructor.name + ': ' + e.message; } };";

#[test]
fn import_meta_resolve_gives_the_url_of_a_relative_and_of_an_absolute_specifier() {
    let mut h = empty();
    h.net.respond("GET", &url("/js/app/main.js"), js("const r = (s) => import.meta.resolve(s).replace(location.origin, ''); console.log(import.meta.url.replace(location.origin, ''), r('./a.js'), r('../b.js?x=1#f'), r('/c.js'), import.meta.resolve('http://cdn.test/d.js'), import.meta.resolve('data:text/javascript,1'));"));
    page(&mut h, "<script type=module src='/js/app/main.js'></script>");
    h.settle();
    assert_eq!(log(&mut h), ["/js/app/main.js /js/app/a.js /js/b.js?x=1#f /c.js http://cdn.test/d.js data:text/javascript,1"]);
    // `resolve` loads nothing.
    let paths: Vec<String> = h.net.take_requests().iter().map(|r| r.url.trim_start_matches(ORIGIN).to_string()).collect();
    assert_eq!(paths, ["/page", "/js/app/main.js"]);
}

#[test]
fn import_meta_of_an_inline_module_has_the_base_url_of_the_document() {
    let mut h = empty();
    page(&mut h, "<script type=module>console.log(import.meta.url, import.meta.resolve('./x.js'));</script>");
    h.settle();
    assert_eq!(log(&mut h), [format!("{ORIGIN}/page {ORIGIN}/x.js")]);
    let mut h = empty();
    h.net.respond("GET", &url("/deep/dir/y.js"), js("export const y = import.meta.url;"));
    page(&mut h, "<base href='/deep/dir/'><script type=module>import { y } from './y.js'; console.log(import.meta.url, import.meta.resolve('./x.js'), y);</script>");
    h.settle();
    assert_eq!(log(&mut h), [format!("{ORIGIN}/deep/dir/ {ORIGIN}/deep/dir/x.js {ORIGIN}/deep/dir/y.js")]);
}

#[test]
fn a_bare_specifier_without_an_import_map_does_not_resolve() {
    let mut h = empty();
    h.net.respond("GET", &url("/app"), js("export const v = 'a file with the name of the bare specifier';"));
    page(
        &mut h,
        &format!(
            "<script type=module>{TRY}
               console.log(t(() => import.meta.resolve('app')));
               console.log(t(() => import.meta.resolve('')));
               console.log(t(() => import.meta.resolve('http://[bad')));
               import('app').then((m) => console.log(m.v), (e) => console.log('import:', e.constructor.name));
             </script>
             <script type=module>import 'app'; console.log('this module does not run');</script>"
        ),
    );
    h.settle();
    let lines = log(&mut h);
    assert!(lines[0].starts_with("TypeError: Cannot resolve the module specifier 'app'"), "{lines:?}");
    assert!(lines[1].starts_with("TypeError: Cannot resolve the module specifier ''"), "{lines:?}");
    assert!(lines[2].starts_with("TypeError: Cannot resolve the module specifier 'http://[bad'"), "{lines:?}");
    assert!(lines.contains(&"import: TypeError".to_string()), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("ERROR") && l.contains("Cannot load the module 'app'")), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains("does not run") || l.contains("a file")), "{lines:?}");
    // The page asks for no file with the name of the bare specifier.
    assert_eq!(h.net.take_requests().len(), 1);
}

#[test]
fn import_meta_resolve_uses_the_import_map() {
    let mut h = empty();
    page(
        &mut h,
        &format!(
            r#"<script type="importmap">{{ "imports": {{ "app": "/lib/app-1.js", "kit/": "/kit-2/", "/old/x.js": "/new/x.js", "https://cdn.test/": "/vendor/", "none": null, "gone/": null, "dir/": "/not-a-dir" }} }}</script>
               <script type=module>{TRY}
                 const r = (s) => t(() => import.meta.resolve(s).replace(location.origin, ''));
                 console.log(r('app'), r('kit/a/b.js'), r('./old/x.js'), r('https://cdn.test/lib.js'), r('kit'));
                 console.log(r('none'));
                 console.log(r('gone/x.js'));
                 console.log(r('dir/x.js'));
                 console.log(r('kit/../../up.js'));
               </script>"#
        ),
    );
    h.settle();
    let lines = log(&mut h);
    assert!(lines[0].starts_with("/lib/app-1.js /kit-2/a/b.js /new/x.js /vendor/lib.js TypeError: Cannot resolve the module specifier 'kit'"), "{lines:?}");
    for line in &lines[1..] {
        assert!(line.starts_with("TypeError: Cannot resolve the module specifier"), "{lines:?}");
    }
    assert_eq!(lines.len(), 5);
}

#[test]
fn the_scopes_of_an_import_map_apply_to_the_modules_in_them() {
    let mut h = empty();
    h.net.respond("GET", &url("/a/main.js"), js("import { v } from 'dep'; import { w } from '/a/deep/inner.js'; console.log('a', v, w, import.meta.resolve('dep').replace(location.origin, ''), import.meta.resolve('only-top').replace(location.origin, ''));"));
    h.net.respond("GET", &url("/a/deep/inner.js"), js("import { v } from 'dep'; export const w = v + ' ' + import.meta.resolve('dep').replace(location.origin, '');"));
    h.net.respond("GET", &url("/b.js"), js("import { v } from 'dep'; console.log('b', v, import.meta.resolve('dep').replace(location.origin, ''));"));
    h.net.respond("GET", &url("/exact.js"), js("import { v } from 'dep'; console.log('exact', v);"));
    h.net.respond("GET", &url("/dep-top.js"), js("export const v = 'top';"));
    h.net.respond("GET", &url("/dep-a.js"), js("export const v = 'scope a';"));
    h.net.respond("GET", &url("/dep-deep.js"), js("export const v = 'scope deep';"));
    h.net.respond("GET", &url("/dep-exact.js"), js("export const v = 'scope exact';"));
    page(
        &mut h,
        r#"<script type="importmap">{
             "imports": { "dep": "/dep-top.js", "only-top": "/only-top.js" },
             "scopes": { "/a/": { "dep": "/dep-a.js" }, "/a/deep/": { "dep": "/dep-deep.js" }, "/exact.js": { "dep": "/dep-exact.js" } }
           }</script>
           <script type=module src='/a/main.js'></script>
           <script type=module src='/b.js'></script>
           <script type=module src='/exact.js'></script>"#,
    );
    h.settle();
    assert_eq!(log(&mut h), ["a scope a scope deep /dep-deep.js /dep-a.js /only-top.js", "b top /dep-top.js", "exact scope exact"]);
}

#[test]
fn import_meta_resolve_converts_its_argument_to_a_string() {
    let mut h = empty();
    page(
        &mut h,
        &format!(
            r#"<script type="importmap">{{ "imports": {{ "undefined": "/u.js", "5": "/five.js", "null": "/n.js" }} }}</script>
               <script type=module>{TRY}
                 const {{ resolve }} = import.meta;
                 const r = (...a) => t(() => resolve(...a).replace(location.origin, ''));
                 console.log(r(), r(5), r(null), r({{ toString: () => './o.js' }}), r(Symbol()), t(() => new resolve('./x.js')));
                 const d = Object.getOwnPropertyDescriptor(import.meta, 'resolve');
                 console.log(typeof resolve, resolve.length, resolve.name, 'prototype' in resolve, d.writable, d.enumerable, d.configurable);
                 console.log(Object.getPrototypeOf(import.meta), Object.keys(import.meta).join(), import.meta === import.meta, import.meta.resolve === resolve);
               </script>"#
        ),
    );
    h.settle();
    let lines = log(&mut h);
    assert!(lines[0].starts_with("/u.js /five.js /n.js /o.js TypeError: "), "{lines:?}");
    assert!(lines[0].matches("TypeError: ").count() == 2, "{lines:?}");
    assert_eq!(lines[1..], ["function 1 resolve false true true true", "null url,resolve true true"]);
}

#[test]
fn import_loads_the_url_that_import_meta_resolve_gives() {
    let mut h = empty();
    for path in ["/lib/app-1.js", "/kit-2/part.js", "/rel.js", "/scoped/dep.js"] {
        h.net.respond("GET", &url(path), js("export const here = import.meta.url;"));
    }
    h.net.respond("GET", &url("/scoped/main.js"), js("export const pairs = Promise.all(['dep', 'app'].map(async (s) => [import.meta.resolve(s), (await import(s)).here]));"));
    page(
        &mut h,
        r#"<script type="importmap">{ "imports": { "app": "/lib/app-1.js", "kit/": "/kit-2/", "dep": "/nowhere.js" }, "scopes": { "/scoped/": { "dep": "/scoped/dep.js" } } }</script>
           <script type=module>
             const pairs = await Promise.all(['app', 'kit/part.js', './rel.js'].map(async (s) => [import.meta.resolve(s), (await import(s)).here]));
             pairs.push(...await (await import('/scoped/main.js')).pairs);
             console.log(pairs.length, pairs.every(([a, b]) => a === b), pairs.map(([a]) => a.replace(location.origin, '')).join());
           </script>"#,
    );
    h.settle();
    assert_eq!(log(&mut h), ["5 true /lib/app-1.js,/kit-2/part.js,/rel.js,/scoped/dep.js,/lib/app-1.js"]);
}

#[test]
fn a_second_import_map_does_not_change_a_specifier_of_the_first() {
    let mut h = empty();
    page(
        &mut h,
        r#"<script type="importmap">{ "imports": { "app": "/one.js" }, "scopes": { "/": { "dep": "/dep-one.js" } } }</script>
           <script type="importmap">{ "imports": { "app": "/two.js", "more": "/more.js" }, "scopes": { "/": { "dep": "/dep-two.js", "other": "/other.js" } } }</script>
           <script type="importmap">{ "imports": [] }</script>
           <script type=module>console.log(['app', 'more', 'dep', 'other'].map((s) => import.meta.resolve(s).replace(location.origin, '')).join());</script>"#,
    );
    h.settle();
    let lines = log(&mut h);
    assert!(lines[0].starts_with("ERROR uncaught TypeError"), "{lines:?}");
    assert_eq!(lines[1], "/one.js,/more.js,/dep-one.js,/other.js");
}

#[test]
fn import_meta_of_a_frame_resolves_against_the_module_of_the_frame() {
    let mut h = empty();
    h.net.respond(
        "GET",
        &url("/sub/frame"),
        ScriptedResponse::html(
            r#"<!doctype html><script type="importmap">{ "imports": { "app": "./frame-app.js" } }</script>
               <script type=module src="mod/f.js"></script>
               <script type=module>console.log('frame inline', import.meta.url, import.meta.resolve('./i.js'));</script>"#,
        ),
    );
    let text = "const r = (s) => { try { return import.meta.resolve(s).replace(location.origin, ''); } catch (e) { return e.constructor === TypeError ? 'TypeError' : 'an error of another realm'; } }; console.log(who, import.meta.url.replace(location.origin, ''), r('./x.js'), r('app'), r('page-only'));";
    h.net.respond("GET", &url("/sub/mod/f.js"), js(&format!("const who = 'frame';{text}")));
    h.net.respond("GET", &url("/top/p.js"), js(&format!("const who = 'page';{text}")));
    page(
        &mut h,
        r#"<script type="importmap">{ "imports": { "app": "/page-app.js", "page-only": "/page-only.js" } }</script>
           <iframe src="/sub/frame"></iframe>
           <script type=module src="/top/p.js"></script>"#,
    );
    h.settle();
    let mut lines = log(&mut h);
    lines.sort();
    assert_eq!(
        lines,
        [
            format!("frame /sub/mod/f.js /sub/mod/x.js /sub/frame-app.js TypeError"),
            format!("frame inline {ORIGIN}/sub/frame {ORIGIN}/sub/i.js"),
            format!("page /top/p.js /top/x.js /page-app.js /page-only.js"),
        ]
    );
}

/// `importValue` of a ShadowRealm loads through the module loader of the page, with the module map and the origin of
/// the document that made the ShadowRealm: a `blob:` URL of the document, a file, and a file relative to the script
/// that made it. `import()` in the code of `evaluate` loads too. Chrome has no ShadowRealm.
#[test]
fn a_shadow_realm_imports_through_the_page() {
    let mut h = empty();
    h.net.respond("GET", &url("/m.js"), js("export const x = 'file';"));
    h.net.respond("GET", &url("/lib/x.js"), js("export const x = 'lib';"));
    h.net.respond("GET", &url("/lib/s.js"), js("globalThis.out = {}; globalThis.note = (k) => [(v) => { out[k] = v; }, (e) => { out[k] = String(e); }]; new ShadowRealm().importValue('./x.js', 'x').then(...note('relative'));"));
    h.net.respond("GET", &url("/none.js"), ScriptedResponse::new(404, "text/plain", b""));
    page(
        &mut h,
        "<script src=/lib/s.js></script><script>
        const blob = URL.createObjectURL(new Blob(['export const x = 42;'], { type: 'text/javascript' }));
        new ShadowRealm().importValue(blob, 'x').then(...note('blob'));
        new ShadowRealm().importValue('/m.js', 'x').then(...note('file'));
        new ShadowRealm().importValue('/none.js', 'x').then(...note('missing'));
        globalThis.r = new ShadowRealm();
        r.evaluate(`globalThis.got = 'waits'; import('/m.js').then((m) => { globalThis.got = m.x; }, (e) => { globalThis.got = String(e); }); 0`);
        </script>",
    );
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    let out = h.page.eval("JSON.stringify([out.relative, out.blob, out.file, out.missing.split(':')[0], r.evaluate('got')])").unwrap();
    assert_eq!(out, r#"["lib",42,"file","TypeError","file"]"#);
    h.page.take_log();
}

/// `import.meta` of a module of a ShadowRealm has no object of the realm of the document. With a function of the
/// document, the code of the ShadowRealm makes a function that runs with the global object of the document.
#[test]
fn import_meta_of_a_shadow_realm_has_no_function_of_the_document() {
    let mut h = empty();
    let module = "let reached = 'none';
        for (const k of Reflect.ownKeys(import.meta)) {
            const v = import.meta[k];
            if (typeof v === 'function') reached = v.constructor('return typeof document')();
            else if (typeof v === 'object' && v !== null) reached = 'object';
        }
        export const x = [import.meta.url, typeof import.meta.resolve, reached, Object.getPrototypeOf(import.meta) === null, typeof document].join(' ');";
    h.net.respond("GET", &url("/meta.js"), js(module));
    page(
        &mut h,
        "<script>globalThis.out = 'waits'; new ShadowRealm().importValue('/meta.js', 'x').then((v) => { out = v; }, (e) => { out = String(e); });</script>
         <script type=module>globalThis.own = typeof import.meta.resolve + ' ' + import.meta.resolve('./a.js');</script>",
    );
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
    assert_eq!(h.page.eval("out").unwrap(), format!("{} undefined none true undefined", url("/meta.js")));
    // A module of the document has `resolve`.
    assert_eq!(h.page.eval("own").unwrap(), format!("function {}", url("/a.js")));
    h.page.take_log();
}
