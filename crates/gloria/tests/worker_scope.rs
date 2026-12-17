//! The global scope of a dedicated worker: its own properties, the globals that need no document, the network,
//! and `importScripts`. A worker has no document and no node.

mod common;
mod workers;

use gloria::host::ScriptedResponse;
use workers::{ask, errors, eval, eval_worker, json, run, script};

#[test]
fn the_global_scope_is_a_dedicated_worker_global_scope() {
    let mut h = eval_worker(&[]);
    assert_eq!(
        ask(
            &mut h,
            "[self === globalThis, self instanceof DedicatedWorkerGlobalScope, self instanceof WorkerGlobalScope, self instanceof EventTarget,
              Object.prototype.toString.call(self), typeof window, typeof document, typeof parent, typeof top, typeof frames,
              name, origin, isSecureContext, String(location), location.href, location.protocol, location.host, location.pathname, location.search, location.origin,
              location instanceof WorkerLocation, navigator instanceof WorkerNavigator, typeof Navigator, typeof Location]"
        ),
        r#"[true,true,true,true,"[object DedicatedWorkerGlobalScope]","undefined","undefined","undefined","undefined","undefined","","http://portal.test",false,"http://portal.test/eval.js","http://portal.test/eval.js","http:","portal.test","/eval.js","","http://portal.test",true,true,"undefined","undefined"]"#
    );
    // The constructors of the interfaces of the scope are not for scripts, and `location` cannot change.
    assert_eq!(
        ask(&mut h, "[() => new DedicatedWorkerGlobalScope(), () => new WorkerGlobalScope(), () => new WorkerLocation(), () => new WorkerNavigator(), () => { 'use strict'; location.href = '/x'; }].map((f) => { try { f(); return 'ok'; } catch (e) { return e.name; } })"),
        r#"["TypeError","TypeError","TypeError","TypeError","TypeError"]"#
    );
    assert_eq!(
        ask(&mut h, "[typeof navigator.userAgent, navigator.onLine, typeof navigator.language, Array.isArray(navigator.languages), typeof navigator.hardwareConcurrency, navigator.platform === undefined, 'cookieEnabled' in navigator, 'sendBeacon' in navigator, 'serviceWorker' in navigator]"),
        r#"["string",true,"string",true,"number",false,false,false,false]"#
    );
}

#[test]
fn the_name_and_the_query_of_the_url_come_from_the_constructor() {
    let mut h = workers::page(&[]);
    h.net.respond("GET", "http://portal.test/dir/w.js?v=2", script("postMessage([name, location.search, location.hash, location.pathname, new URL('x.js', location.href).href]);"));
    eval(&mut h, "globalThis.out = null; const w = new Worker('dir/w.js?v=2#part', { name: 'the name' }); w.onmessage = (e) => { out = e.data; }; 0");
    assert_eq!(json(&mut h, "out"), r##"["the name","?v=2","#part","/dir/w.js","http://portal.test/dir/x.js"]"##);
}

/// The globals of the scope of a worker that are functions.
const FUNCTIONS: &str = "
    postMessage close importScripts addEventListener removeEventListener dispatchEvent
    setTimeout clearTimeout setInterval clearInterval queueMicrotask structuredClone reportError atob btoa
    fetch XMLHttpRequest Headers Request Response FormData Blob File FileList FileReader URL URLSearchParams URLPattern URL.createObjectURL
    TextEncoder TextDecoder AbortController AbortSignal EventTarget Event CustomEvent ErrorEvent MessageEvent PromiseRejectionEvent ProgressEvent SecurityPolicyViolationEvent ReportingObserver ReportBody
    DOMException MessageChannel MessagePort BroadcastChannel Worker WebSocket EventSource CloseEvent
    IDBFactory IDBDatabase IDBTransaction IDBObjectStore IDBIndex IDBKeyRange IDBCursor IDBCursorWithValue IDBRequest IDBOpenDBRequest IDBVersionChangeEvent IDBRecord DOMStringList Permissions PermissionStatus navigator.permissions.query Scheduler scheduler.postTask scheduler.yield TaskController TaskSignal TaskPriorityChangeEvent
    WorkerGlobalScope DedicatedWorkerGlobalScope WorkerLocation WorkerNavigator
    crypto.getRandomValues crypto.randomUUID crypto.subtle.digest
    crypto.subtle.encrypt crypto.subtle.decrypt crypto.subtle.sign crypto.subtle.verify crypto.subtle.importKey crypto.subtle.exportKey
    crypto.subtle.generateKey crypto.subtle.deriveBits crypto.subtle.deriveKey crypto.subtle.wrapKey crypto.subtle.unwrapKey
    CryptoKey SubtleCrypto
    performance.now performance.mark performance.measure performance.getEntriesByType PerformanceObserver PerformanceEntry PerformanceResourceTiming performance.setResourceTimingBufferSize
    console.log console.error console.warn console.info console.debug
    Promise Map WeakRef Intl.DateTimeFormat
    WebAssembly.compileStreaming WebAssembly.instantiateStreaming WebAssembly.Module WebAssembly.Memory WebAssembly.CompileError
    ReadableStream WritableStream TransformStream CompressionStream DecompressionStream TextEncoderStream TextDecoderStream
    ByteLengthQueuingStrategy CountQueuingStrategy ReadableStreamBYOBReader ReadableByteStreamController ReadableStreamBYOBRequest
    OffscreenCanvas OffscreenCanvasRenderingContext2D ImageBitmap ImageBitmapRenderingContext createImageBitmap
    CanvasGradient CanvasPattern Path2D ImageData TextMetrics DOMMatrix DOMMatrixReadOnly DOMPoint DOMPointReadOnly DOMRect DOMRectReadOnly DOMQuad QuotaExceededError
    TrustedHTML TrustedScript TrustedScriptURL TrustedTypePolicy TrustedTypePolicyFactory trustedTypes.createPolicy
    FontFace FontFaceSet FontFaceSetLoadEvent fonts.add fonts.check fonts.load
";

/// The globals of the scope of a worker that are objects.
const OBJECTS: &str = "self globalThis location navigator performance console crypto crypto.subtle navigator.languages fonts indexedDB scheduler trustedTypes navigator.permissions";

/// The names that a worker does not have. The first line has the things of a document. The second line has the
/// interfaces of workers that are not implemented: the table is in docs/browser-design.md, section 12.
const ABSENT: &str = "
    window document parent top frames Window Document Node Element HTMLElement Text NodeList DOMParser XMLSerializer Range MutationObserver
    IntersectionObserver ResizeObserver Image localStorage sessionStorage history History Storage alert confirm prompt requestAnimationFrame
    cancelAnimationFrame getComputedStyle matchMedia scrollTo open focus innerWidth screen CSS CSSStyleSheet customElements
    HTMLCanvasElement CanvasRenderingContext2D getSelection Selection UIEvent MouseEvent KeyboardEvent
    StorageEvent PopStateEvent Navigator Location requestIdleCallback AbstractRange StaticRange
    MutationRecord IntersectionObserverEntry ResizeObserverEntry ResizeObserverSize
    SharedWorker ServiceWorker Worklet WebSocketStream caches WebGLRenderingContext WebGL2RenderingContext
    Animation AnimationEffect KeyframeEffect AnimationTimeline DocumentTimeline AnimationPlaybackEvent CSSAnimation CSSTransition
    navigator.serviceWorker navigator.storage navigator.locks navigator.sendBeacon navigator.cookieEnabled
    PerformanceNavigationTiming performance.timing performance.navigation SharedWorkerGlobalScope ServiceWorkerGlobalScope FileReaderSync
    ononline_missing
";

#[test]
fn each_global_of_a_worker_is_implemented_or_absent() {
    let mut h = eval_worker(&[]);
    let list = |names: &str| names.split_ascii_whitespace().map(workers::quote).collect::<Vec<_>>().join(",");
    let kinds = |h: &mut workers::Harness, names: &str| -> Vec<(String, String)> {
        let code = format!("[{}].map((x) => {{ try {{ const v = (0, eval)(x); return v === null ? 'null' : typeof v; }} catch (e) {{ return 'throws ' + e.name; }} }})", list(names));
        let found: String = ask(h, &code);
        let found: Vec<String> = found.trim_matches(|c| c == '[' || c == ']').split(',').map(|s| s.trim_matches('"').to_string()).collect();
        names.split_ascii_whitespace().map(str::to_string).zip(found).collect()
    };
    let mut wrong = Vec::new();
    for (name, kind) in kinds(&mut h, FUNCTIONS) {
        if kind != "function" {
            wrong.push(format!("{name}: {kind}, not a function"));
        }
    }
    for (name, kind) in kinds(&mut h, OBJECTS) {
        if kind != "object" {
            wrong.push(format!("{name}: {kind}, not an object"));
        }
    }
    for (name, kind) in kinds(&mut h, ABSENT) {
        if kind != "undefined" && kind != "throws ReferenceError" {
            wrong.push(format!("{name}: {kind}, not absent"));
        }
    }
    assert!(wrong.is_empty(), "{} names are wrong:\n{}", wrong.len(), wrong.join("\n"));
    // The handler attributes are properties of the global object.
    assert_eq!(
        ask(&mut h, "['onmessage', 'onmessageerror', 'onerror', 'onunhandledrejection', 'onrejectionhandled', 'onlanguagechange', 'ononline', 'onoffline', 'onclick', 'onload'].map((k) => k in self)"),
        "[true,true,true,true,true,true,true,true,false,false]"
    );
}

#[test]
fn the_small_globals_work_in_a_worker() {
    let mut h = eval_worker(&[]);
    assert_eq!(
        ask(
            &mut h,
            "(async () => { const c = new MessageChannel(); const got = new Promise((r) => { c.port2.onmessage = (e) => r(e.data); }); c.port1.postMessage({ a: [1] });
               const t = new EventTarget(); let seen = ''; t.addEventListener('x', (e) => { seen = e.type + e.detail; }); t.dispatchEvent(new CustomEvent('x', { detail: 7 }));
               const ac = new AbortController(); ac.abort();
               const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode('abc')));
               const clone = structuredClone(new Map([[1, new Date(5)]]));
               return [btoa('worker'), atob('d29ya2Vy'), new TextDecoder().decode(new TextEncoder().encode('é')), new URL('/a?b=1', location.href).searchParams.get('b'),
                 (await got).a[0], seen, ac.signal.aborted, digest[0], crypto.randomUUID().length, crypto.getRandomValues(new Uint8Array(4)).length,
                 clone.get(1).getTime(), typeof performance.now(), await new Blob(['bl', 'ob']).text(), new Intl.NumberFormat('en').format(1234.5) !== ''];
             })()"
        ),
        r#"["d29ya2Vy","worker","é","1",1,"x7",true,186,36,4,5,"number","blob",true]"#
    );
    // The console of a worker writes to the console log of the page.
    ask(&mut h, "console.log('from the worker', 1); console.error('bad'); 0");
    let log: Vec<String> = h.page.take_log().into_iter().map(|l| l.text).collect();
    assert_eq!(log, vec!["from the worker 1", "bad"]);
}

#[test]
fn a_worker_sends_requests_with_fetch_and_xhr() {
    let mut h = eval_worker(&[]);
    h.net.respond("GET", "http://portal.test/api/data", ScriptedResponse::new(200, "application/json", br#"{"n": 5}"#).header("Set-Cookie", "seen=1; Path=/"));
    h.net.respond("POST", "http://portal.test/api/save", ScriptedResponse::new(201, "text/plain", b"saved"));
    h.net.respond("GET", "http://other.test/open", ScriptedResponse::new(200, "text/plain", b"open data").header("Access-Control-Allow-Origin", "*"));
    h.net.respond("GET", "http://other.test/closed", ScriptedResponse::new(200, "text/plain", b"closed data"));
    h.page.eval("document.cookie = 'sid=abc'; 0").unwrap();
    assert_eq!(ask(&mut h, "fetch('/api/data').then(async (r) => [r.status, r.type, r.url, (await r.json()).n])"), r#"[200,"basic","http://portal.test/api/data",5]"#);
    assert_eq!(ask(&mut h, "fetch('/api/save', { method: 'POST', body: 'x=1' }).then(async (r) => [r.status, await r.text()])"), r#"[201,"saved"]"#);
    assert_eq!(ask(&mut h, "fetch('http://other.test/open').then(async (r) => [r.type, await r.text()])"), r#"["cors","open data"]"#);
    assert_eq!(ask(&mut h, "fetch('http://other.test/closed').then(() => 'read', (e) => e.name)"), r#""TypeError""#);
    assert_eq!(ask(&mut h, "fetch('http://other.test/closed', { mode: 'no-cors' }).then(async (r) => [r.type, r.status, await r.text()])"), r#"["opaque",0,""]"#);
    assert_eq!(
        ask(&mut h, "new Promise((done) => { const x = new XMLHttpRequest(); x.open('GET', '/api/data'); x.responseType = 'json'; x.onload = () => done([x.status, x.response.n, x.getResponseHeader('content-type')]); x.send(); })"),
        r#"[200,5,"application/json"]"#
    );
    assert_eq!(ask(&mut h, "(() => { const x = new XMLHttpRequest(); x.open('GET', '/api/data', false); x.send(); return [x.status, x.responseText, x.responseXML]; })()"), r#"[200,"{\"n\": 5}",null]"#);
    assert_eq!(ask(&mut h, "(() => { const c = new AbortController(); const p = fetch('/api/data', { signal: c.signal }).then(() => 'read', (e) => e.name); c.abort(); return p; })()"), r#""AbortError""#);
    // The requests of a worker are requests of its origin: the cookies, the `Referer` header with the URL of the
    // script of the worker, and the `Origin` header.
    let requests = h.net.take_requests();
    let header = |r: &gloria::host::Request, name: &str| r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone());
    assert_eq!(header(&requests[0], "Cookie").as_deref(), Some("sid=abc"));
    assert_eq!(header(&requests[0], "Referer").as_deref(), Some("http://portal.test/eval.js"));
    assert_eq!(header(&requests[1], "Cookie").as_deref(), Some("sid=abc; seen=1"));
    assert_eq!(header(&requests[1], "Origin").as_deref(), Some("http://portal.test"));
    assert_eq!(header(&requests[2], "Origin").as_deref(), Some("http://portal.test"));
    assert_eq!(header(&requests[2], "Cookie"), None);
    assert_eq!(header(&requests[2], "Referer").as_deref(), Some("http://portal.test/"));
    // The cookie of the response is in the jar of the page. A worker has no `document.cookie`.
    assert_eq!(h.page.eval("document.cookie").unwrap(), "sid=abc; seen=1");
    assert_eq!(errors(&mut h).len(), 1, "the line for the response that CORS blocked");
}

#[test]
fn import_scripts_loads_and_runs_scripts_in_the_call() {
    let mut h = eval_worker(&[
        ("/lib/a.js", "var a = 1; self.order = (self.order || '') + 'a';\nfunction fromA() { return new Error('made in a'); }"),
        ("/lib/b.js", "let b = a + 1; order += 'b'; importScripts('lib/c.js');"),
        ("/lib/c.js", "var c = 3; order += 'c';"),
        ("/lib/throws.js", "order += 't';\nthrow new RangeError('from the script');"),
        ("/lib/syntax.js", "var = ;"),
    ]);
    // The scripts run in order, in the global scope, before the call returns. A relative URL has the URL of the
    // script of the worker as its base, also in a script that `importScripts` loaded.
    assert_eq!(ask(&mut h, "[importScripts('/lib/a.js', 'lib/b.js'), order, a, typeof b, c, importScripts()]"), r#"[null,"abc",1,"number",3,null]"#);
    assert_eq!(ask(&mut h, "fromA().stack.split('\\n')[1].trim()"), r#""at fromA (http://portal.test/lib/a.js:2:31)""#);
    // An error of a script goes to the caller. The scripts after it do not run.
    assert_eq!(ask(&mut h, "(() => { order = ''; try { importScripts('/lib/throws.js', '/lib/a.js'); } catch (e) { return [e.name, e.message, order]; } })()"), r#"["RangeError","from the script","t"]"#);
    assert_eq!(ask(&mut h, "(() => { try { importScripts('/lib/syntax.js'); } catch (e) { return e.name; } })()"), r#""SyntaxError""#);
    // A script that does not load, and a response that is not a script.
    h.net.respond("GET", "http://portal.test/lib/html.js", ScriptedResponse::new(200, "text/html", b"order += 'h';"));
    h.net.respond("GET", "http://portal.test/lib/moved.js", ScriptedResponse::redirect(301, "/lib/c.js"));
    assert_eq!(
        ask(&mut h, "(() => { order = ''; return ['/lib/missing.js', '/lib/html.js', 'http://[', '/lib/moved.js'].map((u) => { try { importScripts(u); return 'ran'; } catch (e) { return e.name; } }).concat(order); })()"),
        r#"["NetworkError","NetworkError","SyntaxError","ran","c"]"#
    );
    // A URL that is not valid stops the call before the first request.
    h.net.take_requests();
    assert_eq!(ask(&mut h, "(() => { order = ''; try { importScripts('/lib/a.js', 'http://['); } catch (e) { return [e.name, order]; } })()"), r#"["SyntaxError",""]"#);
    assert!(h.net.take_requests().is_empty());
}

#[test]
fn import_scripts_loads_a_script_of_another_origin() {
    let mut h = eval_worker(&[]);
    h.net.respond("GET", "http://cdn.test/lib.js", script("self.lib = 'from the cdn';"));
    h.net.respond("GET", "http://cdn.test/secret.txt", ScriptedResponse::new(200, "text/plain", b"a secret that is not a script"));
    h.page.eval("document.cookie = 'sid=abc'; 0").unwrap();
    assert_eq!(ask(&mut h, "(importScripts('http://cdn.test/lib.js'), lib)"), r#""from the cdn""#);
    // The request is a `no-cors` request, as the request of a `script` element is. The worker gets the effects of
    // the script, and not its text: a response that is not a script does not run, and its text is in no error.
    assert_eq!(ask(&mut h, "(() => { try { importScripts('http://cdn.test/secret.txt'); } catch (e) { return [e.name, e.message.includes('secret that')]; } })()"), r#"["NetworkError",false]"#);
    let requests = h.net.take_requests();
    assert!(requests[0].headers.iter().all(|(n, _)| !n.eq_ignore_ascii_case("Cookie")), "{:?}", requests[0].headers);
}

#[test]
fn a_module_worker_has_no_import_scripts() {
    let mut h = workers::page(&[]);
    h.net.respond("GET", "http://portal.test/m.js", script("try { importScripts('/a.js'); } catch (e) { postMessage(e.name); }"));
    eval(&mut h, "globalThis.out = null; const w = new Worker('/m.js', { type: 'module' }); w.onmessage = (e) => { out = e.data; }; 0");
    assert_eq!(json(&mut h, "out"), r#""TypeError""#);
    run(&mut h);
}

#[test]
fn a_worker_compresses_and_reads_the_body_of_a_response() {
    let mut h = eval_worker(&[]);
    let found: String = ask(&mut h, "(async () => { const packed = await new Response(new Blob(['aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa']).stream().pipeThrough(new CompressionStream('gzip'))).arrayBuffer(); const text = await new Response(new Blob([packed]).stream().pipeThrough(new DecompressionStream('gzip'))).text(); return [packed.byteLength < 64, text.length]; })()");
    assert_eq!(found, "[true,64]");
}
