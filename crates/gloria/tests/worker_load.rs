//! The script of a dedicated worker: a `blob:` URL, a `data:` URL, a module with imports, and the request that
//! loads the script.

mod common;
mod workers;

use gloria::host::ScriptedResponse;
use workers::{errors, eval, json, page, run, script, script_errors, WATCH};

fn header(r: &gloria::host::Request, name: &str) -> Option<String> {
    r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

#[test]
fn a_blob_url_is_the_script_of_a_worker() {
    let mut h = page(&[]);
    h.net.respond("GET", "http://portal.test/api", ScriptedResponse::new(200, "text/plain", b"api data"));
    h.page.eval("document.cookie = 'sid=abc'; 0").unwrap();
    eval(
        &mut h,
        &format!(
            "{WATCH} const source = `postMessage([location.protocol, location.href === self.url, origin, typeof importScripts]);
               self.url = location.href; onmessage = async (e) => postMessage([location.href === e.data, await (await fetch('http://portal.test/api')).text()]);`;
             globalThis.url = URL.createObjectURL(new Blob([source], {{ type: 'text/javascript' }}));
             globalThis.w = watch(new Worker(url)); w.postMessage(url);
             // The page has the script: the URL is not needed after the constructor.
             URL.revokeObjectURL(url); 0"
        ),
    );
    assert_eq!(json(&mut h, "out"), r#"["message:[\"blob:\",false,\"http://portal.test\",\"function\"]","message:[true,\"api data\"]"]"#);
    // The worker has the origin of its owner: its request has the cookies of the page.
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1, "the script of a blob URL is not a request of the network");
    assert_eq!(header(&requests[0], "Cookie").as_deref(), Some("sid=abc"));
    // A URL that was revoked before the constructor does not load. A blob without a type is a script also.
    eval(&mut h, "out.length = 0; watch(new Worker(url), 'revoked '); watch(new Worker(URL.createObjectURL(new Blob(['postMessage(1)']))), 'plain '); 0");
    assert_eq!(json(&mut h, "out.sort()"), r#"["plain message:1","revoked error:Event|||0|true"]"#);
    assert_eq!(errors(&mut h).len(), 1);
}

#[test]
fn a_data_url_is_the_script_of_a_worker_with_an_opaque_origin() {
    let mut h = page(&[("/echo.js", "postMessage('same origin')")]);
    h.net.respond("GET", "http://portal.test/api", ScriptedResponse::new(200, "text/plain", b"api data"));
    h.net.respond("GET", "http://portal.test/open", ScriptedResponse::new(200, "text/plain", b"open data").header("Access-Control-Allow-Origin", "*"));
    h.page.eval("document.cookie = 'sid=abc'; 0").unwrap();
    eval(
        &mut h,
        &format!(
            "{WATCH} const source = `onmessage = async (e) => {{
               const read = (u, o) => fetch(u, o).then((r) => r.text(), (x) => x.name);
               let made; try {{ new Worker('http://portal.test/echo.js'); made = 'made'; }} catch (x) {{ made = x.name; }}
               postMessage([origin, location.protocol, location.origin, location.pathname.slice(0, 15), made, await read('http://portal.test/api'), await read('http://portal.test/open'),
                 await read('http://portal.test/open', {{ credentials: 'include' }})]); }};`;
             globalThis.w = watch(new Worker('data:text/javascript,' + encodeURIComponent(source))); w.postMessage(1);
             watch(new Worker('data:text/javascript;base64,' + btoa('postMessage(6 * 7)')), 'base64 '); 0"
        ),
    );
    assert_eq!(json(&mut h, "out.sort()"), r#"["base64 message:42","message:[\"null\",\"data:\",\"null\",\"text/javascript\",\"SecurityError\",\"TypeError\",\"open data\",\"TypeError\"]"]"#);
    // No request of the worker has the cookies of the page, and each one says that its origin is opaque.
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 3);
    for r in &requests {
        assert_eq!(header(r, "Cookie"), None, "{}", r.url);
        assert_eq!(header(r, "Origin").as_deref(), Some("null"), "{}", r.url);
    }
}

#[test]
fn a_module_worker_loads_its_imports() {
    let mut h = page(&[
        (
            "/app/main.js",
            "import { twice, where } from './lib/math.js';\nimport data from './data.json' with { type: 'json' };\n
             const late = await import('./lib/late.js');\n
             postMessage([twice(data.n), where, import.meta.url, late.default, typeof importScripts, this === undefined, typeof self.onmessage]);\n
             self.onmessage = async (e) => postMessage((await import(e.data)).default);",
        ),
        ("/app/lib/math.js", "import { base } from './base.js'; export const twice = (n) => n * base; export const where = import.meta.url;"),
        ("/app/lib/base.js", "export const base = 2;"),
        ("/app/lib/late.js", "export default 'late';"),
    ]);
    h.net.respond("GET", "http://portal.test/app/data.json", ScriptedResponse::new(200, "application/json", br#"{"n": 21}"#));
    h.page.eval("document.cookie = 'sid=abc'; 0").unwrap();
    eval(&mut h, &format!("{WATCH} globalThis.w = watch(new Worker('/app/main.js', {{ type: 'module' }})); 0"));
    assert_eq!(json(&mut h, "out"), r#"["message:[42,\"http://portal.test/app/lib/math.js\",\"http://portal.test/app/main.js\",\"late\",\"function\",true,\"object\"]"]"#);
    let requests = h.net.take_requests();
    let urls: Vec<&str> = requests.iter().map(|r| r.url.trim_start_matches("http://portal.test/app/")).collect();
    assert_eq!(urls, ["main.js", "lib/math.js", "data.json", "lib/base.js", "lib/late.js"]);
    // The files of the modules are requests of the worker: the cookies, and the script of the worker as the referrer.
    assert_eq!(header(&requests[1], "Cookie").as_deref(), Some("sid=abc"));
    assert_eq!(header(&requests[1], "Referer").as_deref(), Some("http://portal.test/app/main.js"));
    // The module map of the worker is not the module map of the document: the document loads the file again.
    h.net.respond("GET", "http://portal.test/app/lib/count.js", script("globalThis.count = (globalThis.count || 0) + 1; export default globalThis.count;"));
    eval(&mut h, "out.length = 0; w.postMessage('./lib/count.js'); w.postMessage('./lib/count.js'); const s = document.createElement('script'); s.type = 'module'; s.textContent = `import n from '/app/lib/count.js'; out.push('page ' + n);`; document.body.append(s); 0");
    assert_eq!(json(&mut h, "out.sort()"), r#"["message:1","message:1","page 1"]"#);
    assert_eq!(h.net.take_requests().len(), 2);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_message_for_a_module_worker_waits_for_its_imports() {
    let mut h = page(&[("/main.js", "import { f } from './dep.js'; onmessage = (e) => postMessage(f(e.data));"), ("/dep.js", "export const f = (n) => n + 1;")]);
    h.net.hold("GET", "http://portal.test/dep.js");
    h.page.eval(&format!("{WATCH} globalThis.w = watch(new Worker('/main.js', {{ type: 'module' }})); w.postMessage(1); 0")).unwrap();
    for _ in 0..8 {
        h.page.pump();
    }
    assert_eq!(h.page.worker_stats().engines, 1);
    h.page.eval("w.postMessage(2); 0").unwrap();
    h.page.pump();
    assert_eq!(json(&mut h, "out"), "[]");
    h.net.release("GET", "http://portal.test/dep.js");
    run(&mut h);
    assert_eq!(json(&mut h, "out"), r#"["message:2","message:3"]"#);
}

#[test]
fn a_module_worker_reports_the_errors_of_its_graph() {
    let mut h = page(&[
        ("/missing.js", "import './none.js'; postMessage('ran');"),
        ("/syntax.js", "import './bad.js'; postMessage('ran');"),
        ("/bad.js", "export const = 1;"),
        ("/throws.js", "postMessage('before');\nthrow new RangeError('in the module');"),
        ("/name.js", "import { nope } from './ok.js'; postMessage('ran');"),
        ("/ok.js", "export const yes = 1;"),
    ]);
    eval(&mut h, &format!("{WATCH} for (const name of ['missing', 'syntax', 'throws', 'name']) {{ const w = watch(new Worker('/' + name + '.js', {{ type: 'module' }}), name + ' '); w.addEventListener('error', (e) => e.preventDefault()); }} 0"));
    let out = json(&mut h, "out.sort().map((x) => x.split('|').slice(0, 2).join('|'))");
    assert!(out.contains(r#""missing error:ErrorEvent|Uncaught"#), "{out}");
    assert!(out.contains(r#""syntax error:ErrorEvent|Uncaught SyntaxError"#), "{out}");
    assert!(out.contains(r#""throws message:\"before\"","throws error:ErrorEvent|Uncaught RangeError: in the module""#) || out.contains(r#""throws error:ErrorEvent|Uncaught RangeError: in the module","throws message:\"before\"""#), "{out}");
    assert!(out.contains(r#""name error:ErrorEvent|Uncaught SyntaxError"#), "{out}");
    assert!(!out.contains("ran"), "{out}");
    assert_eq!(script_errors(&mut h), Vec::new());
}

#[test]
fn the_request_for_the_script_has_the_credentials_of_the_options() {
    let mut h = page(&[("/c.js", ""), ("/m1.js", ""), ("/m2.js", ""), ("/m3.js", "")]);
    h.page.eval("document.cookie = 'sid=abc'; 0").unwrap();
    eval(
        &mut h,
        "new Worker('/c.js', { credentials: 'omit' }); new Worker('/m1.js', { type: 'module' }); new Worker('/m2.js', { type: 'module', credentials: 'omit' }); new Worker('/m3.js', { type: 'module', credentials: 'include' }); 0",
    );
    let cookies: Vec<(String, Option<String>)> = h.net.take_requests().iter().map(|r| (r.url.rsplit('/').next().unwrap().to_string(), header(r, "Cookie"))).collect();
    // A classic worker sends the credentials to its origin: the option is for a module worker.
    assert_eq!(
        cookies,
        [("c.js".to_string(), Some("sid=abc".to_string())), ("m1.js".to_string(), Some("sid=abc".to_string())), ("m2.js".to_string(), None), ("m3.js".to_string(), Some("sid=abc".to_string()))]
    );
    run(&mut h);
}

#[test]
fn the_script_is_utf_8_text() {
    let mut h = page(&[]);
    h.net.respond("GET", "http://portal.test/u.js", ScriptedResponse::new(200, "application/javascript; charset=gbk", "\u{feff}postMessage('中文 é')".as_bytes()));
    eval(&mut h, &format!("{WATCH} watch(new Worker('/u.js')); 0"));
    assert_eq!(json(&mut h, "out"), r#"["message:\"中文 é\""]"#);
}
