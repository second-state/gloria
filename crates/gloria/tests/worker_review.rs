//! Workers: the attack tests of an independent review. Each test is one attempt to read data of another origin
//! through a worker, to stop the page or to use its memory without a limit, or to use a worker or a port that
//! belongs to another global scope.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use workers::{errors, json, quote, run, script, EVAL};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

fn tick(h: &mut Harness) {
    for _ in 0..3 {
        h.clock.advance(20.0);
        run(h);
    }
}

/// Pumps the page a number of times. The clock moves, so the timers run. A request can stay open.
fn pumps(h: &mut Harness, count: usize) {
    for _ in 0..count {
        h.clock.advance(20.0);
        h.page.pump();
    }
}

const TOOLS: &str = "<script>var answer; function ask(w, code) { answer = 'no answer'; w.onmessage = (e) => { answer = e.data; }; w.postMessage(code); }
                 function attempt(f) { try { const v = f(); return typeof v === 'object' ? 'object' : String(v); } catch (e) { return 'throws ' + e.name; } }</script>";

/// A page at `http://a.test/` with a secret, a cookie, and a frame with the URL `frame_url` and the body
/// `frame_body`. The two origins have the worker script `/eval.js` (`workers::EVAL`) and the text `/private`.
fn pair_at(frame_url: &str, frame_body: &str, sandbox: Option<&str>) -> Harness {
    let mut h = empty();
    let attr = sandbox.map(|s| format!(" sandbox='{s}'")).unwrap_or_default();
    h.net.respond(
        "GET",
        &format!("{A}/"),
        ScriptedResponse::html(&format!(
            "<!doctype html><body>{TOOLS}<script>var secret = 'the secret of a'; document.cookie = 'sid=a-cookie'; var seen = []; onerror = (m) => {{ seen.push(m); }};</script><iframe id=f{attr} src='{frame_url}'></iframe>"
        )),
    );
    h.net.respond("GET", frame_url, ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}<script>var secret = 'the secret of the frame';</script>{frame_body}")));
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/eval.js"), script(EVAL));
        h.net.respond("GET", &format!("{origin}/private"), ScriptedResponse::new(200, "text/plain", format!("private data of {origin}").as_bytes()));
    }
    h.page.navigate(&format!("{A}/"));
    tick(&mut h);
    h
}

fn pair(frame_body: &str, sandbox: Option<&str>) -> Harness {
    pair_at(&format!("{B}/frame"), frame_body, sandbox)
}

fn top(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    tick(h);
    out
}

fn frame(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval_in_frame(0, code).unwrap_or_else(|e| panic!("{code}: {e}"));
    tick(h);
    out
}

/// Evaluates code in the worker `w` of the page, or of the frame.
fn ask_top(h: &mut Harness, code: &str) -> String {
    top(h, &format!("ask(w, {}); 0", quote(code)));
    json(h, "answer")
}

fn ask_frame(h: &mut Harness, code: &str) -> String {
    frame(h, &format!("ask(w, {}); 0", quote(code)));
    h.page.eval_in_frame(0, "JSON.stringify(answer)").unwrap()
}

fn header(r: &gloria::host::Request, name: &str) -> Option<String> {
    r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

// ---- (a) Data of another origin ----

#[test]
fn import_scripts_does_not_tell_the_status_or_the_type_of_a_response_of_another_origin() {
    let mut h = pair("", None);
    h.net.respond("GET", &format!("{B}/forbidden.js"), ScriptedResponse::new(403, "text/javascript", b"var x = 1;"));
    h.net.respond("GET", &format!("{B}/doc.pdf"), ScriptedResponse::new(200, "application/pdf", b"%PDF"));
    h.net.respond("GET", &format!("{A}/hop"), ScriptedResponse::redirect(302, &format!("{B}/inner/place?token=t0ken")));
    h.net.respond("GET", &format!("{B}/inner/place?token=t0ken"), ScriptedResponse::new(200, "application/json", b"{\"k\": 1}"));
    h.net.respond("GET", &format!("{B}/data.js"), ScriptedResponse::new(200, "text/javascript", b"var account = 12345678; undefinedFunctionOfB(account);"));
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    let probe = |h: &mut Harness, url: &str| ask_top(h, &format!("(() => {{ try {{ importScripts('{url}'); return 'ran'; }} catch (e) {{ return e.name + '|' + e.message + '|' + e.stack; }} }})()"));
    for (url, secrets) in [
        (format!("{B}/forbidden.js"), vec!["403"]),
        (format!("{B}/doc.pdf"), vec!["application"]),
        (format!("{A}/hop"), vec!["json", "inner", "t0ken"]),
        (format!("{B}/private"), vec!["text/plain", "private data"]),
        (format!("{B}/data.js"), vec!["12345678", "undefinedFunctionOfB", "account"]),
    ] {
        let got = probe(&mut h, &url);
        assert!(got.starts_with("\"NetworkError|"), "{url}: {got}");
        for secret in secrets {
            assert!(!got.contains(secret), "{url}: the error has '{secret}': {got}");
        }
    }
    // The script of the own origin tells its reason: the worker can read that response.
    h.net.respond("GET", &format!("{A}/own.pdf"), ScriptedResponse::new(200, "application/pdf", b"%PDF"));
    assert!(probe(&mut h, "/own.pdf").contains("application/pdf"));
}

#[test]
fn the_script_of_a_worker_does_not_come_from_another_origin_through_a_redirect() {
    let mut h = pair("", None);
    h.net.respond("GET", &format!("{A}/hop.js"), ScriptedResponse::redirect(302, &format!("{B}/eval.js")));
    h.net.respond("GET", &format!("{A}/hop-data.js"), ScriptedResponse::redirect(302, "data:text/javascript,postMessage(origin)"));
    h.net.respond("GET", &format!("{A}/hop-own.js"), ScriptedResponse::redirect(302, &format!("{A}/eval.js")));
    top(&mut h, "var log = []; for (const u of ['/hop.js', '/hop-data.js']) { const v = new Worker(u); v.onerror = (e) => { log.push(u + ' error ' + (e.message || '') + (e.filename || '')); e.preventDefault(); }; v.onmessage = (e) => log.push(u + ' message ' + e.data); } 0");
    tick(&mut h);
    assert_eq!(json(&mut h, "log"), r#"["/hop.js error ","/hop-data.js error "]"#);
    assert_eq!(h.page.worker_stats().started, 0);
    // The lines of the console log do not have the text of the script of b.
    assert!(errors(&mut h).iter().all(|l| !l.contains("onmessage")));
    // A redirect in the origin works, and the worker has the URL after the redirect.
    top(&mut h, "var w = new Worker('/hop-own.js'); 0");
    assert_eq!(ask_top(&mut h, "[location.href, origin]"), r#"["http://a.test/eval.js","http://a.test"]"#);
}

#[test]
fn a_module_worker_does_not_read_a_module_of_another_origin_without_cors() {
    let mut h = pair("", None);
    h.net.respond("GET", &format!("{B}/mod.js"), script("export const k = 'the module of b';"));
    h.net.respond("GET", &format!("{B}/open.js"), script("export const k = 'the open module of b';").header("Access-Control-Allow-Origin", "*"));
    h.net.respond("GET", &format!("{A}/static.js"), script(&format!("import {{ k }} from '{B}/mod.js'; postMessage(k);")));
    h.net.respond("GET", &format!("{A}/dynamic.js"), script(&format!("onmessage = async (e) => {{ try {{ const m = await import(e.data); postMessage(m.k || Object.keys(m).join()); }} catch (x) {{ postMessage('throws ' + x.name + ': ' + x.message); }} }};")));
    top(&mut h, "var log = []; var s = new Worker('/static.js', { type: 'module' }); s.onmessage = (e) => log.push(e.data); s.onerror = (e) => { log.push('error: ' + e.message); e.preventDefault(); }; 0");
    tick(&mut h);
    let log = json(&mut h, "log");
    assert!(log.starts_with(r#"["error: "#) && !log.contains("the module of b"), "{log}");
    for kind in ["{ type: 'module' }", "{}"] {
        top(&mut h, &format!("var w = new Worker('/dynamic.js', {kind}); 0"));
        top(&mut h, &format!("ask(w, '{B}/mod.js'); 0"));
        let got = json(&mut h, "answer");
        assert!(got.starts_with("\"throws ") && !got.contains("the module of b"), "{kind}: {got}");
        top(&mut h, &format!("ask(w, '{B}/private'); 0"));
        let got = json(&mut h, "answer");
        assert!(got.starts_with("\"throws ") && !got.contains("private data") && !got.contains("text/plain"), "{kind}: {got}");
        // A module with CORS loads.
        top(&mut h, &format!("ask(w, '{B}/open.js'); 0"));
        assert_eq!(json(&mut h, "answer"), r#""the open module of b""#, "{kind}");
        top(&mut h, "w.terminate(); 0");
    }
}

#[test]
fn a_worker_of_a_frame_ends_when_the_frame_shows_a_document_of_another_origin() {
    // The frame has the origin of the page first.
    let mut h = pair_at(&format!("{A}/inner"), "", None);
    h.net.respond("GET", &format!("{B}/next"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}<script>var got = []; onmessage = (e) => got.push(String(e.data));</script>")));
    frame(&mut h, "var w = new Worker('/eval.js'); var fromWorker = []; w.onmessage = (e) => fromWorker.push(e.data);
                   w.postMessage('(setInterval(() => postMessage(\"tick of the worker of a\"), 5), onmessage = (e) => postMessage([\"echo\", e.data]), 0)'); 0");
    assert_eq!(h.page.worker_stats().live, 1);
    // The page keeps the `Worker` object and the constructor of the frame: the two documents have one origin.
    top(&mut h, "var old = frames[0].w, OldWorker = frames[0].Worker, got = []; old.addEventListener('message', (e) => got.push(e.data)); 0");
    assert!(json(&mut h, "got").contains("tick of the worker of a"));
    top(&mut h, &format!("document.getElementById('f').src = '{B}/next'; 0"));
    tick(&mut h);
    assert_eq!(h.page.eval_in_frame(0, "location.origin").unwrap(), B);
    // The worker ended. Its messages do not go to the new document, and not to the page.
    assert_eq!(h.page.worker_stats().live, 0);
    assert_eq!(h.page.worker_stats().engines, 0);
    top(&mut h, "got.length = 0; 0");
    tick(&mut h);
    assert_eq!(json(&mut h, "got"), "[]");
    assert_eq!(h.page.eval_in_frame(0, "JSON.stringify([got, typeof w, typeof fromWorker])").unwrap(), r#"[[],"undefined","undefined"]"#);
    // The object and the constructor of the document that went away start nothing and reach no worker.
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    let stale = top(&mut h, "[attempt(() => old.postMessage('postMessage(1)')), attempt(() => old.terminate()), attempt(() => new OldWorker('/eval.js')), attempt(() => new OldWorker('data:text/javascript,postMessage(1)'))].join()");
    assert!(stale.split(',').all(|s| s == "undefined" || s == "object" || s.starts_with("throws ")), "{stale}");
    tick(&mut h);
    assert_eq!(h.page.worker_stats().live, 1, "{stale}");
    assert_eq!(ask_top(&mut h, "origin"), r#""http://a.test""#);
    assert_eq!(json(&mut h, "got"), "[]");
}

#[test]
fn the_worker_object_of_a_frame_of_the_same_origin_does_not_confuse_the_owners() {
    let mut h = pair_at(&format!("{A}/inner"), "", None);
    frame(&mut h, "var w = new Worker('/eval.js'); 0");
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    assert_eq!(ask_frame(&mut h, "(self.mark = 'frame', 1)"), "1");
    assert_eq!(ask_top(&mut h, "(self.mark = 'top', 1)"), "1");
    // The page uses the object of the frame. The message goes to the worker of the frame, or to no worker:
    // it does not go to the worker of the page.
    top(&mut h, "var seen = []; frames[0].w.onmessage = (e) => seen.push(e.data); frames[0].w.postMessage('mark'); 0");
    let seen = json(&mut h, "seen");
    assert!(seen == "[]" || seen == r#"["frame"]"#, "{seen}");
    // A `Worker` that the page makes with the constructor of the frame.
    top(&mut h, "var made = new frames[0].Worker('/eval.js'); var fromMade = 'none'; made.onmessage = (e) => { fromMade = e.data; }; made.postMessage('origin'); 0");
    let from_made = json(&mut h, "fromMade");
    assert!(from_made == r#""none""# || from_made == r#""http://a.test""#, "{from_made}");
    assert_eq!(ask_top(&mut h, "mark"), r#""top""#);
    assert_eq!(ask_frame(&mut h, "mark"), r#""frame""#);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_port_of_a_worker_does_not_go_to_a_document_of_another_origin() {
    let mut h = pair("<script>var got = []; onmessage = (e) => got.push([String(e.data), e.ports.length]);</script>", None);
    top(&mut h, "var w = new Worker('/eval.js'); var port; w.onmessage = (e) => { if (e.ports[0]) port = e.ports[0]; }; w.postMessage('(self.c = new MessageChannel(), c.port1.onmessage = (m) => c.port1.postMessage(eval(m.data)), postMessage(0, [c.port2]), 0)'); 0");
    assert_eq!(top(&mut h, "port instanceof MessagePort"), "true");
    // The window of the frame takes no port, with each form of the call.
    assert_eq!(
        top(&mut h, "[attempt(() => frames[0].postMessage('x', '*', [port])), attempt(() => frames[0].postMessage('x', { targetOrigin: '*', transfer: [port] })), attempt(() => frames[0].postMessage({ port }, '*'))].join()"),
        "throws DataCloneError,throws DataCloneError,throws DataCloneError"
    );
    assert_eq!(h.page.eval_in_frame(0, "JSON.stringify(got)").unwrap(), "[]");
    // The port works after the attempts.
    top(&mut h, "var back; port.onmessage = (e) => { back = e.data; }; port.postMessage('origin'); 0");
    assert_eq!(json(&mut h, "back"), r#""http://a.test""#);
    // The frame cannot name the end of the port: a message of a script is data.
    frame(&mut h, "var w = new Worker('/eval.js'); 0");
    let forged = r#"new Promise((r) => { const c = new MessageChannel(); c.port1.onmessage = (e) => r(['got', e.data]); setTimeout(() => r('nothing'), 30);
        postMessage([{ ref: 0 }, [['Port', 2]], [2]]); postMessage(JSON.stringify([{ ref: 0 }, [['Port', 3]], [3]])); })"#;
    frame(&mut h, &format!("var all = []; w.onmessage = (e) => all.push(e.ports.length + ':' + typeof e.data); w.postMessage({}); 0", quote(forged)));
    tick(&mut h);
    let all = h.page.eval_in_frame(0, "JSON.stringify(all)").unwrap();
    assert!(!all.contains("1:") && !all.contains("got"), "{all}");
    top(&mut h, "back = undefined; port.postMessage('1 + 1'); 0");
    assert_eq!(json(&mut h, "back"), "2");
}

#[test]
fn a_worker_with_an_opaque_origin_has_no_data_of_the_site_of_its_owner() {
    let mut h = pair("", None);
    h.net.respond("GET", &format!("{A}/api.js"), ScriptedResponse::new(200, "text/javascript", b"self.fromApi = 'ran';"));
    top(&mut h, &format!("var w = new Worker('data:text/javascript,' + encodeURIComponent({})); 0", quote(EVAL)));
    assert_eq!(ask_top(&mut h, "[origin, location.origin, location.protocol, location.href.slice(0, 21), isSecureContext]"), r#"["null","null","data:","data:text/javascript,",false]"#);
    h.net.take_requests();
    // The data of the owner: the worker reads no response, with each kind of request.
    assert_eq!(ask_top(&mut h, "fetch('http://a.test/private', { credentials: 'include' }).then((r) => r.text(), (e) => e.name)"), r#""TypeError""#);
    assert_eq!(ask_top(&mut h, "fetch('http://a.test/private', { mode: 'no-cors', credentials: 'include' }).then(async (r) => [r.type, r.status, await r.text()])"), r#"["opaque",0,""]"#);
    assert_eq!(ask_top(&mut h, "(() => { const x = new XMLHttpRequest(); x.open('GET', 'http://a.test/private', false); x.withCredentials = true; try { x.send(); } catch (e) { return [e.name, x.responseText, x.status]; } return x.responseText; })()"), r#"["NetworkError","",0]"#);
    let got = ask_top(&mut h, "(() => { try { importScripts('http://a.test/private'); return 'ran'; } catch (e) { return e.name + e.message; } })()");
    assert!(got.starts_with("\"NetworkError") && !got.contains("private data") && !got.contains("text/plain"), "{got}");
    // No request tells b the URL of the owner.
    assert_eq!(ask_top(&mut h, "fetch('http://b.test/private', { mode: 'no-cors' }).then((r) => r.type)"), r#""opaque""#);
    for r in h.net.take_requests() {
        if r.url.starts_with(B) {
            assert_eq!(header(&r, "Referer"), None, "{}", r.url);
            assert_eq!(header(&r, "Cookie"), None, "{}", r.url);
        }
        if r.method != "GET" || header(&r, "Origin").is_some() {
            assert_eq!(header(&r, "Origin").as_deref(), Some("null"), "{}", r.url);
        }
    }
    // A `blob:` URL of the worker is of its origin only: the owner and a second opaque worker do not read it.
    let blob = ask_top(&mut h, "URL.createObjectURL(new Blob(['the blob of the opaque worker']))");
    let blob = blob.trim_matches('"').to_string();
    assert!(blob.starts_with("blob:null/"), "{blob}");
    assert_eq!(ask_top(&mut h, &format!("fetch('{blob}').then((r) => r.text(), (e) => e.name)")), r#""the blob of the opaque worker""#);
    top(&mut h, &format!("var readByTop = 'pending'; fetch('{blob}').then((r) => r.text(), (e) => e.name).then((v) => {{ readByTop = v; }}); 0"));
    assert_eq!(json(&mut h, "readByTop"), r#""TypeError""#);
    top(&mut h, &format!("var w2 = new Worker('data:text/javascript,' + encodeURIComponent({})); var second = 'pending'; w2.onmessage = (e) => {{ second = e.data; }}; w2.postMessage(\"fetch('{blob}').then((r) => r.text(), (e) => e.name)\"); 0", quote(EVAL)));
    assert_eq!(json(&mut h, "second"), r#""TypeError""#);
    assert_eq!(top(&mut h, &format!("attempt(() => new Worker('{blob}'))")), "throws SecurityError");
}

#[test]
fn the_requests_of_a_worker_tell_another_origin_no_more_than_the_requests_of_its_owner() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/page?token=s3cret"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}")).header("Set-Cookie", "strict=1; SameSite=Strict").header("Set-Cookie", "plain=1"));
    h.net.respond("GET", &format!("{A}/eval.js"), script(EVAL));
    h.net.respond("GET", &format!("{B}/open"), ScriptedResponse::new(200, "text/plain", b"open").header("Access-Control-Allow-Origin", "*"));
    h.page.navigate(&format!("{A}/page?token=s3cret"));
    tick(&mut h);
    top(&mut h, &format!("var w = new Worker('/eval.js'); var bw = new Worker(URL.createObjectURL(new Blob([{}], {{ type: 'text/javascript' }}))); 0", quote(EVAL)));
    // The request for the script of the worker has the cookies of the owner, and the worker has them also.
    let loads = h.net.take_requests();
    let load = loads.iter().find(|r| r.url.ends_with("/eval.js")).expect("the page loads the script");
    assert_eq!(header(load, "Cookie").as_deref(), Some("strict=1; plain=1"));
    let fetch_b = "fetch('http://b.test/open').then((r) => r.text())";
    top(&mut h, &format!("{fetch_b}; 0"));
    let of_page = h.net.take_requests();
    assert_eq!(ask_top(&mut h, fetch_b), r#""open""#);
    let of_worker = h.net.take_requests();
    top(&mut h, &format!("ask(bw, {}); 0", quote(fetch_b)));
    assert_eq!(json(&mut h, "answer"), r#""open""#);
    let of_blob_worker = h.net.take_requests();
    for (who, requests) in [("page", &of_page), ("worker", &of_worker), ("blob worker", &of_blob_worker)] {
        assert_eq!(requests.len(), 1, "{who}");
        let referer = header(&requests[0], "Referer").unwrap_or_default();
        assert!(!referer.contains("s3cret") && !referer.contains("page") && !referer.contains("blob"), "{who}: {referer}");
        assert_eq!(header(&requests[0], "Cookie"), None, "{who}");
        assert_eq!(header(&requests[0], "Origin").as_deref(), Some(A), "{who}");
    }
}

// ---- (c) The identity of a port and of a worker ----

/// The bindings of a global scope are JavaScript of that scope: a script can change `JSON.stringify` and
/// `Array.prototype.map` under them. Thus the number of an end that a script gives to the page is not a fact.
#[test]
fn a_script_that_forges_the_number_of_an_end_does_not_get_the_port_of_another_origin() {
    // The frame of b has a worker that keeps each port that it gets.
    let mut h = pair("", None);
    let keeper = "self.heard = []; self.kept = []; onmessage = (e) => { if (e.data === 'report') return postMessage([heard, kept.length]);
                  for (const p of e.ports) { kept.push(p); p.onmessage = (m) => { heard.push(m.data); p.postMessage('from the worker of b'); }; } };";
    frame(&mut h, &format!("var wb = new Worker('data:text/javascript,' + encodeURIComponent({})); var report; wb.onmessage = (e) => {{ report = e.data; }}; 0", quote(keeper)));
    // The page of a has a worker. A port goes to it, and a message waits at the port.
    top(&mut h, "var w = new Worker('/eval.js'); var heardByA = []; 0");
    h.page.eval("var c = new MessageChannel(); c.port1.onmessage = (e) => heardByA.push(e.data); w.postMessage('(onmessage = (e) => { self.p = e.ports[0]; p.onmessage = (m) => p.postMessage([\"the worker of a got\", m.data]); }, 0)'); w.postMessage('take', [c.port2]); c.port1.postMessage('the secret of a'); 0").unwrap();
    // Before the page runs its workers, the frame sends messages that name the ends of the first pipes.
    h.page
        .eval_in_frame(
            0,
            "const stringify = JSON.stringify, map = Array.prototype.map;
             for (let end = 1; end < 8; end++) {
               JSON.stringify = (v) => stringify(Array.isArray(v) && v.length === 3 ? [v[0], v[1], [end]] : v);
               wb.postMessage('a forged text');
               JSON.stringify = stringify;
               Array.prototype.map = function (f) { return this.length === 0 ? [end] : map.call(this, f); };
               try { wb.postMessage('a forged list'); } catch (e) {}
               Array.prototype.map = map;
             } 0",
        )
        .unwrap();
    tick(&mut h);
    top(&mut h, "c.port1.postMessage('the second secret of a'); 0");
    frame(&mut h, "wb.postMessage('report'); 0");
    assert_eq!(h.page.eval_in_frame(0, "JSON.stringify(report[0])").unwrap(), "[]");
    // The worker of a has its port, and the two ports talk.
    assert_eq!(json(&mut h, "heardByA"), r#"[["the worker of a got","the secret of a"],["the worker of a got","the second secret of a"]]"#);
    // The forged lists did not close the pipe of a.
    assert_eq!(h.page.worker_stats().port_ends, 2);
}

/// The same attack from the worker: the worker of b forges the ends of a message for its owner.
#[test]
fn a_worker_that_forges_the_number_of_an_end_does_not_give_its_owner_the_port_of_another_origin() {
    let mut h = pair("", None);
    // The worker of a loads slowly: the port for it waits in the page.
    h.net.hold("GET", &format!("{A}/slow.js"));
    h.net.respond("GET", &format!("{A}/slow.js"), script("onmessage = (e) => { const p = e.ports[0]; p.onmessage = (m) => p.postMessage(['the worker of a got', m.data]); };"));
    h.page.eval("var heardByA = []; var w = new Worker('/slow.js'); var c = new MessageChannel(); c.port1.onmessage = (e) => heardByA.push(e.data); w.postMessage('take', [c.port2]); c.port1.postMessage('the secret of a'); 0").unwrap();
    let forger = "const stringify = JSON.stringify; for (let end = 1; end < 8; end++) { JSON.stringify = (v) => stringify(Array.isArray(v) && v.length === 3 ? [v[0], v[1], [end]] : v); postMessage('forged'); } JSON.stringify = stringify;";
    h.page.eval_in_frame(0, &format!("var heard = [], got = 0; var wb = new Worker('data:text/javascript,' + encodeURIComponent({})); wb.onmessage = (e) => {{ for (const p of e.ports) {{ got++; p.onmessage = (m) => heard.push(m.data); p.postMessage('from the frame of b'); }} }}; 0", quote(forger))).unwrap();
    pumps(&mut h, 6);
    h.net.release("GET", &format!("{A}/slow.js"));
    tick(&mut h);
    assert_eq!(h.page.eval_in_frame(0, "JSON.stringify(heard)").unwrap(), "[]");
    assert_eq!(json(&mut h, "heardByA"), r#"[["the worker of a got","the secret of a"]]"#);
}

// ---- (b) The page does not stop, and its memory has limits ----

/// True if each safepoint of the engine collects: the tests then use small counts.
fn stress() -> bool {
    std::env::var_os("GLORIA_GC_STRESS").is_some()
}

fn ev(h: &mut Harness, code: &str) -> String {
    workers::eval(h, code)
}

/// The names of the errors of a list of functions of the page, as JSON text.
const TRY: &str = "globalThis.tryAll = (list) => JSON.stringify(list.map((f) => { try { f(); return 'ok'; } catch (e) { return e.name; } }));";

#[test]
fn a_loop_that_makes_workers_stops_at_the_limit_and_terminate_gives_the_places_back() {
    let mut h = workers::page(&[]);
    let n = if stress() { 12 } else { 40 };
    ev(&mut h, &format!("globalThis.made = []; globalThis.failed = 0; globalThis.spoke = 0; globalThis.make = () => {{ const v = new Worker('data:text/javascript,postMessage(1)'); v.onerror = (e) => {{ failed++; e.preventDefault(); }}; v.onmessage = () => {{ spoke++; }}; made.push(v); }};
                         for (let i = 0; i < {n}; i++) make(); 0"));
    assert_eq!(json(&mut h, "[failed, spoke]"), format!("[{},8]", n - 8));
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines, stats.started), (8, 8, 8));
    assert_eq!(errors(&mut h).len(), n - 8);
    ev(&mut h, "for (const v of made) v.terminate(); made.length = 0; failed = 0; spoke = 0; 0");
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    // A worker that ends in the task that made it gets no engine.
    ev(&mut h, &format!("for (let i = 0; i < {}; i++) {{ make(); made.pop().terminate(); }} 0", n * 3));
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines, stats.started), (0, 0, 8));
    assert_eq!(json(&mut h, "[failed, spoke]"), "[0,0]");
    // The places are free again.
    ev(&mut h, "for (let i = 0; i < 9; i++) make(); 0");
    assert_eq!(json(&mut h, "[failed, spoke]"), "[1,8]");
    // The host sets a limit of at most 64, and 0 stops each worker.
    h.page.set_worker_limit(1000);
    ev(&mut h, &format!("for (let i = 0; i < {}; i++) make(); 0", if stress() { 2 } else { 70 }));
    assert_eq!(h.page.worker_stats().live, if stress() { 10 } else { 64 });
    h.page.set_worker_limit(0);
    ev(&mut h, "for (const v of made) v.terminate(); made.length = 0; failed = 0; make(); 0");
    assert_eq!((h.page.worker_stats().live, json(&mut h, "failed")), (0, "1".to_string()));
}

#[test]
fn workers_that_make_workers_do_not_grow_without_end() {
    let mut h = workers::page(&[("/bomb.js", "self.kids = [new Worker('/bomb.js'), new Worker('/bomb.js'), new Worker('/bomb.js')]; postMessage('up'); setInterval(() => kids.push(new Worker('/bomb.js')), 1);")]);
    ev(&mut h, "globalThis.w = [new Worker('/bomb.js'), new Worker('/bomb.js')]; 0");
    for _ in 0..10 {
        h.clock.advance(5.0);
        run(&mut h);
        let stats = h.page.worker_stats();
        assert!(stats.live <= 8 && stats.engines <= 8, "{stats:?}");
    }
    assert!(h.page.worker_stats().started <= 8, "{:?}", h.page.worker_stats());
    // The page works, and the end of the two workers ends their workers.
    assert_eq!(ev(&mut h, "w[0].terminate(); w[1].terminate(); 1 + 1"), "2");
    run(&mut h);
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    h.page.take_log();
}

#[test]
fn a_flood_of_messages_stops_at_the_limit_of_the_queue() {
    let mut h = workers::page(&[(
        "/w.js",
        "let got = 0; onmessage = (e) => { got++; if (e.data === 'flood') { let sent = 0, name = ''; try { for (let i = 0; i < 5000; i++) { postMessage(i); sent++; } } catch (x) { name = x.name; } self.result = [sent, name]; }
           if (e.data === 'report') postMessage({ result, got }); if (e.data === 'later') { Promise.resolve().then(() => { try { for (;;) postMessage(0); } catch {} }); setTimeout(() => { try { for (;;) postMessage(0); } catch {} }, 0); } };",
    )]);
    ev(&mut h, "globalThis.w = new Worker('/w.js'); globalThis.count = 0; globalThis.last = null; w.onmessage = (e) => { count++; last = e.data; }; 0");
    // The page floods the worker.
    assert_eq!(ev(&mut h, "let sent = 0, name = ''; try { for (let i = 0; i < 5000; i++) { w.postMessage(i); sent++; } } catch (e) { name = e.name; } JSON.stringify([sent, name])"), r#"[1024,"QuotaExceededError"]"#);
    if stress() {
        // The run of 1024 tasks is slow when each safepoint collects.
        ev(&mut h, "w.terminate(); 0");
        assert_eq!(h.page.worker_stats().live, 0);
        return;
    }
    // The worker floods the page, in a task, in a microtask, and in a timer.
    ev(&mut h, "w.postMessage('flood'); 0");
    assert_eq!(json(&mut h, "count"), "1024");
    ev(&mut h, "w.postMessage('report'); 0");
    assert_eq!(json(&mut h, "[last.result, last.got]"), r#"[[1024,"QuotaExceededError"],1026]"#);
    ev(&mut h, "count = 0; w.postMessage('later'); 0");
    tick(&mut h);
    // The timer ran after the page took a part of the messages of the microtask.
    let count: usize = json(&mut h, "count").parse().unwrap();
    assert!((1024..=2048).contains(&count), "{count}");
    // A flood for a worker that ended, and for a port whose worker ended, uses no memory and throws nothing.
    ev(&mut h, "globalThis.c = new MessageChannel(); w.postMessage(0, [c.port2]); 0");
    assert_eq!(ev(&mut h, "w.terminate(); let flood = 'no error'; try { for (let i = 0; i < 3000; i++) { w.postMessage(new ArrayBuffer(1 << 16)); c.port1.postMessage(new ArrayBuffer(1 << 16)); } } catch (e) { flood = e.name; } flood"), "no error");
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.port_ends), (0, 0));
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_message_that_is_too_large_does_not_wait() {
    let mut h = workers::page(&[("/w.js", "onmessage = (e) => postMessage(e.data.byteLength);")]);
    ev(&mut h, &format!("{TRY} globalThis.w = new Worker('/w.js'); globalThis.sizes = []; w.onmessage = (e) => sizes.push(e.data); 0"));
    let size = 64 << 20;
    assert_eq!(
        ev(&mut h, &format!("tryAll([() => w.postMessage(new ArrayBuffer({size} + 1)), () => w.postMessage(new ArrayBuffer({size} - 4096)), () => w.postMessage(new ArrayBuffer(8192)), () => w.postMessage(new ArrayBuffer(16))])")),
        r#"["QuotaExceededError","ok","QuotaExceededError","ok"]"#
    );
    assert_eq!(json(&mut h, "sizes"), format!("[{},16]", size - 4096));
}

#[test]
fn a_transfer_list_with_a_wrong_item_sends_nothing() {
    let mut h = workers::page(&[("/w.js", "let n = 0; onmessage = (e) => { n++; if (e.data === 'count') postMessage(n); };")]);
    ev(&mut h, &format!("{TRY} globalThis.w = new Worker('/w.js'); globalThis.n = -1; w.onmessage = (e) => {{ n = e.data; }}; 0"));
    assert_eq!(
        ev(
            &mut h,
            "const b = new ArrayBuffer(8), d = new ArrayBuffer(8), c = new MessageChannel(), k = new MessageChannel(); d.transfer();
             tryAll([() => w.postMessage(b, [b, b]), () => w.postMessage(d, [d]), () => c.port1.postMessage(0, [c.port1]), () => w.postMessage(0, [c.port1, c.port1]),
                     () => w.postMessage(0, [w]), () => w.postMessage(0, [{}]), () => w.postMessage(0, 5), () => w.postMessage(0, { transfer: 5 }),
                     () => k.port1.postMessage(0, [k.port2]), () => w.postMessage(0, [k.port2])])"
        ),
        r#"["DataCloneError","DataCloneError","DataCloneError","DataCloneError","DataCloneError","DataCloneError","TypeError","TypeError","ok","DataCloneError"]"#
    );
    ev(&mut h, "w.postMessage('count'); 0");
    assert_eq!(json(&mut h, "n"), "1");
    // No end of a pipe stays for the ports of the calls that failed.
    assert_eq!(h.page.worker_stats().port_ends, 0);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

/// A worker that gives each port of a message back to its owner, and that keeps the ports of a `keep` message.
const BACK: &str = "self.kept = []; onmessage = (e) => { if (e.data === 'keep') kept.push(...e.ports); else if (e.data === 'both') { kept[0].postMessage('lost', [e.ports[0]]); } else postMessage('back', [...e.ports]); };";

#[test]
fn a_port_that_goes_through_its_own_pipe_does_not_keep_the_pipe() {
    let mut h = workers::page(&[("/back.js", BACK)]);
    // The port of the channel goes to the worker and comes back: the page has the two ends of one pipe.
    ev(&mut h, "globalThis.w = new Worker('/back.js'); globalThis.came = []; w.onmessage = (e) => came.push(...e.ports); globalThis.c = new MessageChannel(); w.postMessage(0, [c.port2]); 0");
    assert_eq!(json(&mut h, "came.length"), "1");
    assert_eq!(h.page.worker_stats().port_ends, 2);
    ev(&mut h, "c.port1.postMessage('through my own pipe', [came[0]]); 0");
    run(&mut h);
    assert_eq!(h.page.worker_stats().port_ends, 0);
    // Two pipes, and each has an end of the other in its queue.
    ev(&mut h, "came.length = 0; globalThis.c = new MessageChannel(); globalThis.d = new MessageChannel(); w.postMessage(0, [c.port2]); w.postMessage(0, [d.port2]); 0");
    assert_eq!((json(&mut h, "came.length"), h.page.worker_stats().port_ends), ("2".to_string(), 4));
    ev(&mut h, "c.port1.postMessage(0, [came[1]]); d.port1.postMessage(0, [came[0]]); 0");
    run(&mut h);
    assert_eq!(h.page.worker_stats().port_ends, 0);
    // Three heaps: a port goes from the page to the first worker, back, and to the second worker, which has
    // the other port of the channel. The second worker sends the port through its other port.
    ev(&mut h, "came.length = 0; globalThis.v = new Worker('/back.js'); globalThis.c = new MessageChannel(); v.postMessage('keep', [c.port1]); w.postMessage(0, [c.port2]); 0");
    assert_eq!((json(&mut h, "came.length"), h.page.worker_stats().port_ends), ("1".to_string(), 2));
    ev(&mut h, "v.postMessage('both', [came[0]]); 0");
    run(&mut h);
    assert_eq!(h.page.worker_stats().port_ends, 0);
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

/// `serialize` moves the ports and detaches the buffers of the transfer list. The page has 512 pipes at most.
/// The bindings ask the page for the pipes before `serialize` moves a port (`pipesReady` in `common.js`): a
/// `postMessage` that throws `DataCloneError` at the limit leaves each object with its owner, as the HTML
/// Standard says.
#[test]
fn a_port_that_the_page_cannot_send_is_a_port_after_the_call() {
    if stress() {
        // `worker_ports.rs` has the limit. The 512 tasks are slow when each safepoint collects.
        return;
    }
    let mut h = workers::page(&[("/keep.js", "self.kept = []; onmessage = (e) => { kept.push(...e.ports); for (const p of e.ports) p.onmessage = (m) => p.postMessage(m.data + 1); };")]);
    ev(&mut h, "globalThis.w = new Worker('/keep.js'); globalThis.v = new Worker('/keep.js'); for (let i = 0; i < 512; i++) { const c = new MessageChannel(); w.postMessage(0, [c.port2]); } 0");
    assert_eq!(h.page.worker_stats().port_ends, 1024);
    assert_eq!(ev(&mut h, "globalThis.last = new MessageChannel(); let name = 'ok'; try { v.postMessage(0, [last.port2]); } catch (e) { name = e.name; } name"), "DataCloneError");
    // The worker with the pipes ends. The port that did not go is a port: it goes now.
    ev(&mut h, "w.terminate(); 0");
    assert_eq!(h.page.worker_stats().port_ends, 0);
    ev(&mut h, "globalThis.got = null; last.port1.onmessage = (e) => { got = e.data; }; v.postMessage(0, [last.port2]); last.port1.postMessage(41); 0");
    assert_eq!(json(&mut h, "got"), "42");
    assert_eq!(h.page.worker_stats().port_ends, 2);
}

#[test]
fn the_end_of_a_worker_in_the_middle_of_its_work_leaves_nothing() {
    let mut h = workers::page(&[
        ("/module.js", "import { k } from '/dep.js'; postMessage(k);"),
        ("/dep.js", "export const k = 'the module ran';"),
        ("/fetch.js", "fetch('/slow').then((r) => r.text()).then((t) => postMessage(t)); postMessage('started');"),
        ("/close.js", "fetch('/slow').then(() => postMessage('the response came')); setInterval(() => postMessage('tick'), 1); new Worker('/fetch.js'); postMessage('before'); close(); postMessage('after'); try { new Worker('/fetch.js'); } catch (e) { postMessage(e.name); }"),
    ]);
    h.net.respond("GET", &format!("{}/slow", workers::ORIGIN), ScriptedResponse::new(200, "text/plain", b"slow"));
    h.net.hold("GET", &format!("{}/dep.js", workers::ORIGIN));
    h.net.hold("GET", &format!("{}/slow", workers::ORIGIN));
    h.page.eval(&format!("{} globalThis.m = watch(new Worker('/module.js', {{ type: 'module' }}), 'm:'); globalThis.f = watch(new Worker('/fetch.js'), 'f:'); globalThis.c = watch(new Worker('/close.js'), 'c:'); 0", workers::WATCH)).unwrap();
    pumps(&mut h, 5);
    assert_eq!(json(&mut h, "out"), r#"["f:message:\"started\"","c:message:\"before\"","c:message:\"after\""]"#);
    // The worker that called `close()` went away with its worker, its timer, and its request.
    assert_eq!(h.page.worker_stats().live, 2);
    h.page.eval("m.terminate(); f.terminate(); m.postMessage(1); f.postMessage(1); 0").unwrap();
    pumps(&mut h, 2);
    h.net.release("GET", &format!("{}/dep.js", workers::ORIGIN));
    h.net.release("GET", &format!("{}/slow", workers::ORIGIN));
    pumps(&mut h, 5);
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    assert_eq!(json(&mut h, "out.length"), "3");
    assert!(!h.page.is_loading());
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_getter_that_ends_or_moves_things_in_post_message_breaks_nothing() {
    let mut h = workers::page(&[("/echo.js", "onmessage = (e) => postMessage([e.data, e.ports.length]);"), ("/self.js", "onmessage = (e) => { postMessage({ get x() { close(); return 'the last message'; } }); postMessage('after close'); };")]);
    ev(&mut h, &format!("{TRY} globalThis.out = []; globalThis.mk = () => {{ const v = new Worker('/echo.js'); v.onmessage = (e) => out.push(e.data); return v; }}; 0"));
    let got = ev(
        &mut h,
        "const a = mk(), b = mk(), c = mk(), d = mk(), e = mk(), buf = new ArrayBuffer(4), ch = new MessageChannel(), ch2 = new MessageChannel();
         tryAll([
           () => a.postMessage({ get x() { a.terminate(); return 1; } }),
           () => b.postMessage(1, { get transfer() { b.terminate(); return [new ArrayBuffer(1)]; } }),
           () => c.postMessage({ get x() { buf.transfer(); return 1; }, buf }, [buf]),
           () => d.postMessage({ get x() { e.postMessage('stolen', [ch.port2]); return 1; } }, [ch.port2]),
           () => d.postMessage({ get x() { ch2.port2.close(); ch2.port1.close(); return 1; } }, [ch2.port2]),
           () => e.postMessage(0, { transfer: { [Symbol.iterator]() { let i = 0; return { next() { if (i++ === 0) e.terminate(); return { done: i > 2, value: new ArrayBuffer(1) }; } }; } } }),
           () => c.postMessage({ toJSON() { c.terminate(); return 1; }, valueOf() { c.terminate(); return 1; } }),
         ])",
    );
    // Each call ends with a result or a DataCloneError. The page has no panic and no line in the log.
    let names: Vec<String> = got.trim_matches(|c| c == '[' || c == ']').split(',').map(|s| s.trim_matches('"').to_string()).collect();
    assert_eq!(names.len(), 7, "{got}");
    assert!(names.iter().all(|n| n == "ok" || n == "DataCloneError"), "{got}");
    run(&mut h);
    ev(&mut h, "globalThis.s = new Worker('/self.js'); s.onmessage = (e) => out.push(e.data); s.postMessage(0); 0");
    let out = json(&mut h, "out");
    assert!(out.contains(r#"{"x":"the last message"},"after close""#), "{out}");
    run(&mut h);
    let stats = h.page.worker_stats();
    assert!(stats.live <= 2 && stats.port_ends <= 2, "{stats:?}");
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_navigation_in_a_handler_of_a_worker_ends_all_workers() {
    let mut h = empty();
    let busy = "setInterval(() => postMessage('tick'), 1); fetch('/slow'); self.kid = new Worker('data:text/javascript,setInterval(() => postMessage(1), 1)'); kid.onmessage = () => {}; onmessage = (e) => { if (e.ports[0]) { self.port = e.ports[0]; port.onmessage = () => {}; } };";
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><body>first"));
    h.net.respond("GET", &format!("{A}/next"), ScriptedResponse::html("<!doctype html><body>next"));
    h.net.respond("GET", &format!("{A}/busy.js"), script(busy));
    h.net.respond("GET", &format!("{A}/loading.js"), script("postMessage('never')"));
    h.net.hold("GET", &format!("{A}/slow"));
    h.net.hold("GET", &format!("{A}/loading.js"));
    h.page.navigate(&format!("{A}/"));
    tick(&mut h);
    h.page.eval("var c = new MessageChannel(); var ws = [new Worker('/busy.js'), new Worker('/busy.js'), new Worker('/loading.js')]; ws[0].postMessage(0, [c.port2]); var n = 0; ws[1].onmessage = () => { if (++n === 3) location.href = '/next'; c.port1.postMessage(n); ws[0].postMessage(n); }; 0").unwrap();
    for _ in 0..12 {
        pumps(&mut h, 1);
    }
    assert_eq!(h.page.eval("document.body.textContent").unwrap(), "next");
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines, stats.port_ends), (0, 0, 0));
    h.net.release("GET", &format!("{A}/slow"));
    h.net.release("GET", &format!("{A}/loading.js"));
    pumps(&mut h, 3);
    // The new document has all places for its workers.
    h.page.eval("var spoke = 0; for (let i = 0; i < 8; i++) new Worker('data:text/javascript,postMessage(1)').onmessage = () => { spoke++; }; 0").unwrap();
    pumps(&mut h, 3);
    assert_eq!(h.page.eval("spoke").unwrap(), "8");
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

#[test]
fn a_frame_that_goes_away_in_a_handler_of_its_worker_ends_the_worker() {
    for action in ["parent.document.getElementById('f').remove()", "location.href = 'http://b.test/frame'", "parent.location.href = 'http://a.test/inner'"] {
        let mut h = pair_at(&format!("{A}/inner"), "", None);
        h.net.respond("GET", &format!("{B}/frame"), ScriptedResponse::html("<!doctype html><body>b"));
        h.page
            .eval_in_frame(0, &format!("var n = 0; var w = new Worker('data:text/javascript,for (let i = 0; i < 5; i++) postMessage(i); setInterval(() => postMessage(9), 1); onmessage = () => postMessage(8);'); w.onmessage = () => {{ n++; {action}; w.postMessage(1); new Worker('data:text/javascript,postMessage(1)'); }}; 0"))
            .unwrap();
        for _ in 0..10 {
            pumps(&mut h, 1);
        }
        let stats = h.page.worker_stats();
        assert_eq!((stats.live, stats.engines), (0, 0), "{action}");
        assert_eq!(h.page.eval("1 + 1").unwrap(), "2", "{action}");
    }
}

/// The lines of `out` (`workers::WATCH`) that are errors of the step budget.
fn budget_errors(h: &mut Harness) -> usize {
    json(h, "out.filter((x) => x.includes('more steps than the budget')).length").parse().unwrap()
}

#[test]
fn a_task_of_a_worker_that_does_not_end_does_not_stop_the_page() {
    let huge = "x = 1;\n".repeat(200_000);
    let mut h = workers::page(&[
        ("/w.js", "onmessage = (e) => { postMessage('got ' + e.data); if (e.data === 'micro') { const f = () => Promise.resolve().then(f); f(); } if (e.data === 'timers') { const g = () => { setTimeout(g, 0); for (;;) {} }; g(); } if (e.data === 'import') importScripts('/huge.js'); };"),
        ("/huge.js", &huge),
        ("/top.js", "for (;;) {}"),
        ("/module.js", "export {}; for (;;) {}"),
    ]);
    h.page.set_step_budget(100_000);
    // The task of a message runs in slices and has its own budget: make it the budget of the other tasks.
    h.page.set_worker_budget(100_000, 100_000);
    ev(&mut h, &format!("{} globalThis.w = watch(new Worker('/w.js')); w.postMessage('micro'); 0", workers::WATCH));
    assert_eq!((json(&mut h, "out[0]"), budget_errors(&mut h)), (r#""message:\"got micro\"""#.to_string(), 1));
    // The worker lives, and the chain of microtasks ended with the task.
    ev(&mut h, "out.length = 0; w.postMessage('ping'); 0");
    assert_eq!((json(&mut h, "out[0]"), budget_errors(&mut h)), (r#""message:\"got ping\"""#.to_string(), 0));
    assert_eq!(ev(&mut h, "1 + 1"), "2");
    // A script that is too long for one task, in `importScripts` and as the script of a worker.
    ev(&mut h, "w.terminate(); out.length = 0; globalThis.w = watch(new Worker('/w.js')); w.postMessage('import'); watch(new Worker('/top.js'), 't:'); watch(new Worker('/module.js', { type: 'module' }), 'm:'); 0");
    assert_eq!(budget_errors(&mut h), 3);
    // An endless chain of timers: one task for each `pump`.
    ev(&mut h, "out.length = 0; w.postMessage('timers'); 0");
    let before = budget_errors(&mut h);
    for _ in 0..5 {
        pumps(&mut h, 1);
        assert_eq!(ev(&mut h, "1 + 1"), "2");
    }
    let chain = budget_errors(&mut h) - before;
    assert!((4..=6).contains(&chain), "{chain}");
    h.page.take_log();
    h.page.take_events();
}

#[test]
fn the_timers_of_a_worker_use_at_most_the_budget_of_one_task_in_one_pump() {
    let mut h = workers::page(&[("/many.js", "for (let i = 0; i < 30; i++) setTimeout(() => { for (;;) {} }, 0); let n = 0; onmessage = () => { postMessage(++n); for (;;) {} };")]);
    h.page.set_step_budget(100_000);
    // The task of a message runs in slices and has its own budget: make it the budget of the other tasks.
    h.page.set_worker_budget(100_000, 100_000);
    h.page.eval(&format!("{} globalThis.w = watch(new Worker('/many.js')); for (let i = 0; i < 30; i++) w.postMessage(i); 0", workers::WATCH)).unwrap();
    // In one `pump`, the timers and the messages of the worker together get the steps of one task. A task that
    // starts below the budget can use a full budget, so the worker uses less than two budgets.
    let mut most = 0;
    for _ in 0..80 {
        let before = budget_errors(&mut h);
        pumps(&mut h, 1);
        most = most.max(budget_errors(&mut h) - before);
    }
    assert!((1..=2).contains(&most), "{most} tasks of the worker ran to the budget in one pump");
    // All timers and all messages run in the end.
    assert_eq!(budget_errors(&mut h), 60);
    assert_eq!(json(&mut h, "out.filter((x) => x.startsWith('message:')).length"), "30");
    h.page.take_log();
    h.page.take_events();
}

/// A frame of another origin gets at most one half of the workers and of the pipes of the page.
#[test]
fn a_frame_of_another_origin_does_not_take_all_workers_and_all_pipes_of_the_page() {
    let mut h = pair("", None);
    frame(&mut h, "var made = [], failed = 0; for (let i = 0; i < 12; i++) { const v = new Worker('data:text/javascript,' + encodeURIComponent('onmessage = () => { self.kids = [new Worker(location.href), new Worker(location.href)]; }')); v.onerror = (e) => { failed++; e.preventDefault(); }; made.push(v); } 0");
    assert_eq!((h.page.eval_in_frame(0, "failed").unwrap(), h.page.worker_stats().live), ("8".to_string(), 4));
    // The workers of the frame are foreign also: they make no worker above the half.
    frame(&mut h, "for (const v of made) v.postMessage(0); 0");
    assert_eq!(h.page.worker_stats().live, 4);
    // The page has four places.
    top(&mut h, "var mine = [], failedTop = 0, spoke = 0; for (let i = 0; i < 5; i++) { const v = new Worker('/eval.js'); v.onerror = (e) => { failedTop++; e.preventDefault(); }; v.onmessage = () => { spoke++; }; v.postMessage('1'); mine.push(v); } 0");
    assert_eq!((json(&mut h, "[failedTop, spoke]"), h.page.worker_stats().live), ("[1,4]".to_string(), 8));
    h.page.take_log();
    if stress() {
        // The 256 tasks with ports are slow when each safepoint collects.
        return;
    }
    // The pipes: the frame makes 256, and the page then makes its own.
    let pipes = "let sent = 0, name = ''; try { for (let i = 0; i < 600; i++) { const c = new MessageChannel(); (globalThis.kept = globalThis.kept || []).push(c.port1); made[0].postMessage(0, [c.port2]); sent++; } } catch (e) { name = e.name; } JSON.stringify([sent, name])";
    assert_eq!(frame(&mut h, pipes), r#"[256,"DataCloneError"]"#);
    assert_eq!(top(&mut h, "var c = new MessageChannel(), back; c.port1.onmessage = (e) => { back = e.data; }; mine[0].postMessage('(onmessage = (e) => e.ports[0].postMessage(\"the port works\"), 0)'); mine[0].postMessage(0, [c.port2]); 0"), "0");
    assert_eq!(json(&mut h, "back"), r#""the port works""#);
    // A frame with the origin of the page is not foreign.
    let mut h = pair_at(&format!("{A}/inner"), "", None);
    frame(&mut h, "var failed = 0; for (let i = 0; i < 8; i++) new Worker('/eval.js').onerror = (e) => { failed++; e.preventDefault(); }; 0");
    assert_eq!((h.page.eval_in_frame(0, "failed").unwrap(), h.page.worker_stats().live), ("0".to_string(), 8));
}

#[test]
fn the_gc_keeps_a_worker_with_work_that_no_script_has_and_frees_it_after_the_work() {
    let mut h = workers::page(&[]);
    h.page.eval("globalThis.heard = 0; for (let i = 0; i < 6; i++) new Worker('data:text/javascript,setTimeout(() => postMessage(1), 50)').onmessage = () => { heard++; }; 0").unwrap();
    // The collections come while the script loads, before the engine starts, and while the timer waits.
    for _ in 0..6 {
        h.page.gc();
        h.page.pump();
    }
    assert_eq!((h.page.worker_stats().live, json(&mut h, "heard")), (6, "0".to_string()));
    h.clock.advance(60.0);
    run(&mut h);
    assert_eq!(json(&mut h, "heard"), "6");
    // No worker has work, and no script has a `Worker` object: the page ends the workers.
    for _ in 0..4 {
        h.page.gc();
        h.page.pump();
    }
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines), (0, 0));
    // A worker that a script has stays, with and without work.
    h.page.eval("globalThis.w = new Worker('data:text/javascript,onmessage = (e) => postMessage(e.data + 1)'); w.onmessage = (e) => { heard = e.data; }; 0").unwrap();
    for _ in 0..4 {
        h.page.gc();
        h.page.pump();
    }
    ev(&mut h, "w.postMessage(41); 0");
    assert_eq!(json(&mut h, "heard"), "42");
    assert_eq!(errors(&mut h), Vec::<String>::new());
}

/// A measurement, not a check. It needs minutes and some GiB of memory:
/// `cargo test --release -p gloria --test worker_review measure -- --ignored --nocapture --test-threads 1`.
#[test]
#[ignore = "a measurement: the longest pump with the default limits"]
fn measure_the_longest_pump() {
    let timers = "onmessage = () => { for (;;) {} }; for (let i = 0; i < 20; i++) setTimeout(() => { for (;;) {} }, 0);";
    let cases = [("a script, 20 timers, and 20 messages", format!("{timers} for (;;) {{}}")), ("20 timers and 20 messages", timers.to_string())];
    for (what, source) in &cases {
        for count in [1, 8] {
            let mut h = workers::page(&[("/spin.js", source)]);
            h.page.eval(&format!("globalThis.ws = []; for (let i = 0; i < {count}; i++) {{ const v = new Worker('/spin.js'); v.onerror = (e) => e.preventDefault(); for (let k = 0; k < 20; k++) v.postMessage(k); ws.push(v); }} 0")).unwrap();
            let mut times = Vec::new();
            for _ in 0..5 {
                h.clock.advance(20.0);
                let start = std::time::Instant::now();
                h.page.pump();
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            println!("{count} workers, each with {what} that do not end: the pumps took {times:.1?} ms");
            h.page.take_log();
        }
    }
}

/// The first review measured this with the resident memory of the process: 8 workers with 60 MiB in each queue
/// made the process 540 MiB larger, and 16 ports made it 960 MiB larger. The page has one limit for all messages
/// that wait now (`Page::set_message_limit`; the default is 128 MiB).
#[test]
fn the_messages_that_wait_have_one_limit_for_the_page() {
    let size = 60usize << 20;
    let limit = gloria::budget::DEFAULT_MESSAGE_BYTES;
    let mut h = workers::page(&[("/never.js", "")]);
    h.net.hold("GET", &format!("{}/never.js", workers::ORIGIN));
    // Eight workers that load. A script gives each one message of 60 MiB.
    let sent = h.page.eval(&format!("globalThis.ws = []; let sent = 0; for (let i = 0; i < 8; i++) {{ const v = new Worker('/never.js'); const b = new ArrayBuffer({size}); try {{ v.postMessage(b, [b]); sent++; }} catch (e) {{ if (e.name !== 'QuotaExceededError') throw e; }} ws.push(v); }} sent")).unwrap();
    assert_eq!(sent, "2");
    pumps(&mut h, 2);
    assert!(h.page.message_memory() > 2 * size && h.page.message_memory() <= limit);
    // Sixteen ports for a worker that loads. A script gives each one message of 60 MiB.
    let sent = h.page.eval(&format!("globalThis.ports = []; sent = 0; for (let i = 0; i < 16; i++) {{ const c = new MessageChannel(); ws[0].postMessage(0, [c.port2]); const b = new ArrayBuffer({size}); try {{ c.port1.postMessage(b, [b]); sent++; }} catch (e) {{ if (e.name !== 'QuotaExceededError') throw e; }} ports.push(c.port1); }} sent")).unwrap();
    assert_eq!(sent, "0");
    pumps(&mut h, 2);
    assert!(h.page.message_memory() <= limit);
    h.page.eval("for (const v of ws) v.terminate(); 0").unwrap();
    pumps(&mut h, 2);
    assert_eq!((h.page.worker_stats().port_ends, h.page.message_memory()), (0, 0));
}

/// The first review measured this with the resident memory of the process: a worker made 4 `blob:` URLs of
/// 50 MiB and ended, and the page kept 401 MiB until its document went away. The `blob:` URLs of a worker go
/// away with the worker now, and the page has a limit for the Blob objects and the `blob:` URLs
/// (`Page::set_blob_limit`; the default is 256 MiB).
#[test]
fn the_blob_urls_of_a_worker_that_ended_hold_nothing() {
    let limit = gloria::budget::DEFAULT_BLOB_BYTES;
    let mut h = workers::page(&[("/blobs.js", "let n = 0, blobs = []; try { for (let i = 0; i < 4; i++) { blobs.push(new Blob([new Uint8Array(50 << 20)])); URL.createObjectURL(blobs[i]); n++; } } catch (e) { n += e.name; } postMessage(n);")]);
    // Each step of the loop needs 100 MiB: the Blob object, and the URL with its copy. The third step has no memory.
    h.page.eval("globalThis.made = 0; globalThis.b = new Worker('/blobs.js'); b.onmessage = (e) => { made = e.data; }; 0").unwrap();
    pumps(&mut h, 4);
    assert_eq!(json(&mut h, "made"), "\"2RangeError\"");
    let held = h.page.blob_memory();
    assert!(held > 200 << 20 && held <= limit, "{held}");
    h.page.eval("b.terminate(); 0").unwrap();
    pumps(&mut h, 2);
    let stats = h.page.worker_stats();
    assert_eq!((stats.live, stats.engines, h.page.blob_memory()), (0, 0, 0));
}

/// The bindings give their lists to native functions. A script replaces `Array.prototype.push`, to give a list
/// a length of 4294967295. The bindings are trusted code: they call the `push` of the start, so the function
/// of the script does not see the list, and the message arrives (docs/browser-design.md, section 9, "The
/// bindings are trusted code"). Before that rule, the false length kept a native function in a loop until the
/// step budget.
#[test]
fn a_changed_push_does_not_give_a_list_of_the_bindings_a_false_length() {
    let trap = "const push = Array.prototype.push; Array.prototype.push = function (...a) { if (a[0] instanceof ArrayBuffer) { globalThis.trapped = true; this.length = 4294967295; return 0; } return push.apply(this, a); };";
    let mut h = workers::page(&[("/w.js", &format!("onmessage = (e) => {{ {trap} try {{ postMessage(new ArrayBuffer(1)); }} finally {{ Array.prototype.push = push; }} postMessage(typeof trapped); }};"))]);
    let start = std::time::Instant::now();
    ev(&mut h, "globalThis.w = new Worker('/w.js'); globalThis.seen = []; globalThis.got = []; w.onerror = (e) => { seen.push(e.message); e.preventDefault(); }; w.onmessage = (e) => got.push(typeof e.data === 'string' ? e.data : e.data.byteLength); w.postMessage(0); 0");
    assert_eq!(json(&mut h, "[seen.length, got]"), r#"[0,[1,"undefined"]]"#);
    // The same in the page.
    h.page.eval(&format!("setTimeout(() => {{ {trap} try {{ w.postMessage(new ArrayBuffer(1)); }} finally {{ Array.prototype.push = push; }} }}, 0); 0")).unwrap();
    pumps(&mut h, 2);
    assert!(start.elapsed().as_secs() < 10, "the two tasks took {:?}", start.elapsed());
    assert!(!errors(&mut h).iter().any(|l| l.contains("more steps than the budget")));
    assert_eq!(json(&mut h, "[typeof trapped, seen.length, got]"), r#"["undefined",0,[1,"undefined",1,"undefined"]]"#);
}

/// A host can follow redirects itself: the response then has the last URL (`ScriptedResponse::at`). The page
/// did not see the redirect, so it must check the origin of that URL.
#[test]
fn a_redirect_that_the_host_follows_does_not_give_a_worker_the_origin_of_the_last_url() {
    let mut h = pair("", None);
    // The host followed a redirect from a to b, and b answered with a script that a party of a controls (a
    // JSONP response, for example).
    let hostile = "postMessage('runs'); onmessage = async (e) => { postMessage([origin, await fetch('http://b.test/private', { credentials: 'include' }).then((r) => r.text(), (x) => x.name)]); };";
    h.net.respond("GET", &format!("{A}/hop.js"), script(hostile).at(&format!("{B}/jsonp?callback=x")));
    h.net.respond("GET", &format!("{A}/hop-lib.js"), ScriptedResponse::new(200, "text/javascript", b"var account = 12345678; undefinedFunctionOfB(account);").at(&format!("{B}/data.js")));
    h.net.respond("GET", &format!("{A}/hop-private"), ScriptedResponse::new(200, "text/plain", b"private data of b").at(&format!("{B}/private")));
    top(&mut h, "var log = []; var v = new Worker('/hop.js'); v.onerror = (e) => { log.push('error'); e.preventDefault(); }; v.onmessage = (e) => log.push(e.data); v.postMessage(0); 0");
    assert_eq!(json(&mut h, "log"), r#"["error"]"#);
    h.page.take_log();
    // The same for `importScripts`, `fetch`, and `XMLHttpRequest` of a worker, and for `fetch` of the page.
    top(&mut h, "var w = new Worker('/eval.js'); 0");
    let got = ask_top(&mut h, "(() => { try { importScripts('/hop-lib.js'); return 'ran'; } catch (e) { return e.name + '|' + e.message + '|' + e.stack; } })()");
    assert!(got.starts_with("\"NetworkError|") && !got.contains("12345678") && !got.contains("undefinedFunctionOfB"), "{got}");
    assert_eq!(ask_top(&mut h, "fetch('/hop-private').then((r) => r.text(), (e) => e.name)"), r#""TypeError""#);
    assert_eq!(ask_top(&mut h, "fetch('/hop-private', { mode: 'same-origin' }).then((r) => r.text(), (e) => e.name)"), r#""TypeError""#);
    assert_eq!(ask_top(&mut h, "fetch('/hop-private', { mode: 'no-cors' }).then(async (r) => [r.type, await r.text()])"), r#"["opaque",""]"#);
    assert_eq!(ask_top(&mut h, "(() => { const x = new XMLHttpRequest(); x.open('GET', '/hop-private', false); try { x.send(); } catch (e) { return [e.name, x.responseText]; } return x.responseText; })()"), r#"["NetworkError",""]"#);
    top(&mut h, "var read = 'pending'; fetch('/hop-private').then((r) => r.text(), (e) => e.name).then((v) => { read = v; }); 0");
    assert_eq!(json(&mut h, "read"), r#""TypeError""#);
    // With CORS, the response of the last URL is a response for the page.
    h.net.respond("GET", &format!("{A}/hop-open"), ScriptedResponse::new(200, "text/plain", b"open data of b").at(&format!("{B}/open")).header("Access-Control-Allow-Origin", "*"));
    assert_eq!(ask_top(&mut h, "fetch('/hop-open').then(async (r) => [r.type, await r.text()], (e) => e.name)"), r#"["cors","open data of b"]"#);
    // A last URL in the origin is a basic response, as before.
    h.net.respond("GET", &format!("{A}/hop-own"), ScriptedResponse::new(200, "text/plain", b"own data").at(&format!("{A}/other")));
    assert_eq!(ask_top(&mut h, "fetch('/hop-own').then(async (r) => [r.type, r.url, await r.text()], (e) => e.name)"), r#"["basic","http://a.test/other","own data"]"#);
}
