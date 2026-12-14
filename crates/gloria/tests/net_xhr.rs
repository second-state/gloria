//! `XMLHttpRequest` (asynchronous and synchronous), `navigator.sendBeacon`, and the network values of `navigator`.

mod common;

use common::{harness, Harness, ORIGIN};
use gloria::host::{Request, ScriptedResponse};

const OTHER: &str = "http://api.test";

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn header(request: &Request, name: &str) -> Option<String> {
    request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

fn json(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "application/json; charset=utf-8", body.as_bytes())
}

fn page() -> Harness {
    let h = harness("<!doctype html><title>t</title><body><form id=f><input name=user value=li></form></body>");
    h.net.take_requests();
    h
}

/// Starts a request and records its events in `log`.
const WATCH: &str = "globalThis.log = [];
    globalThis.watch = (x) => {
      x.onreadystatechange = () => log.push('state ' + x.readyState);
      for (const t of ['loadstart', 'progress', 'load', 'error', 'abort', 'timeout', 'loadend']) x.addEventListener(t, (e) => log.push(t + ' ' + e.loaded));
      return x;
    };";

#[test]
fn an_asynchronous_request_sends_its_events_in_order() {
    let mut h = page();
    h.net.respond("POST", &format!("{ORIGIN}/api/login"), json(r#"{"ok":true}"#).header("X-A", "1").header("Set-Cookie", "sid=9; Path=/"));
    h.page.eval(WATCH).unwrap();
    let out = eval(
        &mut h,
        "const x = watch(new XMLHttpRequest());
         globalThis.x = x;
         const before = [x.readyState, x.status, x.responseText, x.response];
         x.open('post', '/api/login');
         x.setRequestHeader('Content-Type', 'application/json');
         x.setRequestHeader('X-Token', 'a'); x.setRequestHeader('x-token', 'b');
         x.setRequestHeader('Cookie', 'no=1');
         x.upload.onload = () => log.push('upload load');
         x.send(JSON.stringify({ user: 'li' }));
         let twice = '';
         try { x.send(); } catch (e) { twice = e.name; }
         return [before, x.readyState, twice, log.splice(0)];",
    );
    assert_eq!(out, r#"[[0,0,"",""],1,"InvalidStateError",["state 1","loadstart 0"]]"#);
    h.settle();
    let out = eval(
        &mut h,
        "return [log, x.readyState, x.status, x.responseText, x.response === x.responseText, x.getResponseHeader('x-a'), x.getResponseHeader('set-cookie'), x.getResponseHeader('none'),
                 x.getAllResponseHeaders(), x.responseURL, x.responseXML, document.cookie];",
    );
    assert_eq!(
        out,
        format!(
            r#"[["upload load","state 2","state 3","progress 11","state 4","load 11","loadend 11"],4,200,"{{\"ok\":true}}",true,"1",null,null,"content-type: application/json; charset=utf-8\r\nx-a: 1\r\n","{ORIGIN}/api/login",null,"sid=9"]"#
        )
    );
    let r = &h.net.take_requests()[0];
    assert_eq!(String::from_utf8_lossy(&r.body), r#"{"user":"li"}"#);
    assert_eq!(header(r, "Content-Type").as_deref(), Some("application/json"));
    assert_eq!(header(r, "X-Token").as_deref(), Some("a, b"));
    assert_eq!(header(r, "Cookie"), None);
    assert_eq!(header(r, "Origin").as_deref(), Some(ORIGIN));
}

#[test]
fn the_response_type_selects_the_value_of_the_response() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/data"), json(r#"{"n":[1,2]}"#));
    h.net.respond("GET", &format!("{ORIGIN}/latin"), ScriptedResponse::new(200, "text/plain; charset=iso-8859-1", &[0xe9]));
    h.page
        .eval(
            "globalThis.out = {};
             for (const type of ['json', 'arraybuffer', 'blob', 'text', 'document']) {
               const x = new XMLHttpRequest();
               x.open('GET', '/data');
               x.responseType = type;
               x.onload = () => { out[type] = x.response; };
               x.send();
             }
             const y = new XMLHttpRequest(); y.open('GET', '/latin'); y.onload = () => { out.latin = y.responseText; }; y.send();
             const z = new XMLHttpRequest(); z.open('GET', '/data'); z.overrideMimeType('text/plain; charset=utf-16le'); z.onload = () => { out.override = z.responseText.length; }; z.send(); 0",
        )
        .unwrap();
    h.settle();
    let out = eval(&mut h, "return [out.json.n, out.arraybuffer.byteLength, out.blob.size, out.blob.type, out.text, out.document, out.latin, out.override];");
    assert_eq!(out, "[[1,2],11,11,\"application/json;charset=utf-8\",\"{\\\"n\\\":[1,2]}\",null,\"\u{e9}\",6]");
}

#[test]
fn a_request_that_fails_sends_error_abort_or_timeout() {
    let mut h = page();
    h.page.eval(WATCH).unwrap();
    // A network error.
    h.net.respond("GET", &format!("{ORIGIN}/down"), ScriptedResponse::error("refused"));
    h.page.eval("globalThis.x = watch(new XMLHttpRequest()); x.open('GET', '/down'); x.send(); 0").unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [log.splice(0), x.status, x.readyState, x.responseText];"), r#"[["state 1","loadstart 0","state 4","error 0","loadend 0"],0,4,""]"#);
    // A response of another origin without the CORS header is an error. With the header, the script reads it.
    h.net.respond("GET", &format!("{OTHER}/data"), json("1"));
    h.page.eval(&format!("x = watch(new XMLHttpRequest()); x.open('GET', '{OTHER}/data'); x.send(); 0")).unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [log.splice(0).slice(-2), x.status];"), r#"[["error 0","loadend 0"],0]"#);
    h.net.respond("GET", &format!("{OTHER}/data"), json("1").header("Access-Control-Allow-Origin", "*").header("X-Hidden", "h"));
    h.page.eval(&format!("x = watch(new XMLHttpRequest()); x.open('GET', '{OTHER}/data'); x.send(); 0")).unwrap();
    h.settle();
    assert_eq!(eval(&mut h, "return [log.splice(0).slice(-2), x.status, x.responseText, x.getResponseHeader('x-hidden')];"), r#"[["load 1","loadend 1"],200,"1",null]"#);
    // `abort` after `send`.
    h.net.take_requests();
    h.net.respond("GET", &format!("{ORIGIN}/slow"), json("1"));
    assert_eq!(
        eval(&mut h, "x = watch(new XMLHttpRequest()); x.open('GET', '/slow'); x.send(); x.abort(); return [log.splice(0), x.readyState, x.status];"),
        r#"[["state 1","loadstart 0","state 4","abort 0","loadend 0"],0,0]"#
    );
    h.settle();
    assert_eq!(eval(&mut h, "return log;"), "[]");
    assert!(!h.page.is_loading());
    // A time limit. The network gives no response.
    h.net.hold("GET", &format!("{ORIGIN}/never"));
    h.page.eval("x = watch(new XMLHttpRequest()); x.open('GET', '/never'); x.timeout = 300; x.send(); 0").unwrap();
    h.settle();
    h.clock.advance(300.0);
    h.page.pump();
    assert_eq!(eval(&mut h, "return [log.splice(0), x.readyState];"), r#"[["state 1","loadstart 0","state 4","timeout 0","loadend 0"],4]"#);
    assert!(!h.page.is_loading());
    // The errors of the calls.
    let out = eval(
        &mut h,
        "const names = [];
         const attempt = (f) => { try { f(); names.push('ok'); } catch (e) { names.push(e.name); } };
         const y = new XMLHttpRequest();
         attempt(() => y.send());
         attempt(() => y.setRequestHeader('a', 'b'));
         attempt(() => y.open('TRACE', '/'));
         attempt(() => y.open('bad method', '/'));
         attempt(() => y.open('GET', 'http://'));
         y.responseType = 'json';
         attempt(() => y.responseText);
         attempt(() => y.open('GET', '/', false));
         return [names, XMLHttpRequest.DONE, y.UNSENT, Object.prototype.toString.call(y), y instanceof EventTarget];",
    );
    assert_eq!(out, r#"[["InvalidStateError","InvalidStateError","SecurityError","SyntaxError","SyntaxError","InvalidStateError","InvalidAccessError"],4,0,"[object XMLHttpRequest]",true]"#);
}

#[test]
fn a_synchronous_request_ends_in_the_call_of_send() {
    let mut h = page();
    h.net.respond("GET", &format!("{ORIGIN}/config"), json(r#"{"v":2}"#));
    h.net.respond("POST", &format!("{ORIGIN}/go"), ScriptedResponse::redirect(303, "/config"));
    h.page.eval(WATCH).unwrap();
    let out = eval(
        &mut h,
        "const x = watch(new XMLHttpRequest());
         x.open('GET', '/config', false);
         x.send();
         const y = new XMLHttpRequest();
         y.open('POST', '/go', false);
         y.send('a=1');
         return [x.status, JSON.parse(x.responseText).v, x.readyState, log, y.status, y.responseURL];",
    );
    assert_eq!(out, format!(r#"[200,2,4,["state 1","state 4","load 7","loadend 7"],200,"{ORIGIN}/config"]"#));
    assert_eq!(h.net.take_requests().iter().map(|r| r.method.as_str()).collect::<Vec<_>>(), ["GET", "POST", "GET"]);
    // An error is an exception.
    h.net.respond("GET", &format!("{ORIGIN}/down"), ScriptedResponse::error("refused"));
    assert_eq!(eval(&mut h, "const x = new XMLHttpRequest(); x.open('GET', '/down', false); try { x.send(); } catch (e) { return [e.name, x.status]; }"), r#"["NetworkError",0]"#);
    // An asynchronous request that is open stays open: its response comes after the synchronous one.
    h.net.respond("GET", &format!("{ORIGIN}/a"), ScriptedResponse::new(200, "text/plain", b"async"));
    let out = eval(
        &mut h,
        "globalThis.a = new XMLHttpRequest(); a.open('GET', '/a'); a.send();
         const s = new XMLHttpRequest(); s.open('GET', '/config', false); s.send();
         return [s.status, a.readyState];",
    );
    assert_eq!(out, "[200,1]");
    h.settle();
    assert_eq!(eval(&mut h, "return [a.readyState, a.responseText];"), r#"[4,"async"]"#);
    assert!(!h.page.is_loading());
}

#[test]
fn a_request_sends_form_data_and_credentials() {
    let mut h = page();
    h.page.eval("document.cookie = 'own=1'; 0").unwrap();
    h.net.respond("POST", &format!("{ORIGIN}/form"), json("1"));
    h.page
        .eval(
            "for (const body of [new FormData(document.getElementById('f')), new URLSearchParams({ user: 'li wu' }), null]) {
               const x = new XMLHttpRequest(); x.open('POST', '/form'); x.send(body);
             } 0",
        )
        .unwrap();
    h.settle();
    let requests = h.net.take_requests();
    assert!(header(&requests[0], "Content-Type").unwrap().starts_with("multipart/form-data; boundary="));
    let body = String::from_utf8_lossy(&requests[0].body).to_string();
    assert!(body.contains("Content-Disposition: form-data; name=\"user\"\r\n\r\nli\r\n"), "{body}");
    assert_eq!(header(&requests[1], "Content-Type").as_deref(), Some("application/x-www-form-urlencoded;charset=UTF-8"));
    assert_eq!(String::from_utf8_lossy(&requests[1].body), "user=li+wu");
    assert_eq!(header(&requests[2], "Content-Type"), None);
    assert!(requests.iter().all(|r| header(r, "Cookie").as_deref() == Some("own=1")));
}

/// XHR, "send()": a document body is the whole document, serialized with "require well-formed" false.
#[test]
fn a_request_sends_a_document() {
    let mut h = page();
    h.net.respond("POST", &format!("{ORIGIN}/doc"), json("1"));
    let out = eval(
        &mut h,
        "const html = document.implementation.createHTMLDocument('t');
         html.body.textContent = 'é';
         const xml = new DOMParser().parseFromString('<?pi d?><r xmlns=\"urn:r\"/>', 'application/xml');
         xml.documentElement.setAttributeNS('urn:a', 'x', '1');
         // XML cannot show this comment. The send does not throw.
         xml.documentElement.appendChild(xml.createComment('a--b'));
         // A property of the script does not change the body.
         Object.defineProperty(xml, 'documentElement', { value: null });
         const empty = document.implementation.createDocument(null, null, null);
         const typed = document.implementation.createHTMLDocument('u');
         const sent = [];
         for (const body of [html, xml, empty, typed]) {
           const x = new XMLHttpRequest(); x.open('POST', '/doc');
           if (body === typed) x.setRequestHeader('Content-Type', 'text/plain');
           try { x.send(body); sent.push('sent'); } catch (e) { sent.push(e.name); }
         }
         return sent;",
    );
    assert_eq!(out, r#"["sent","sent","sent","sent"]"#);
    h.settle();
    let requests = h.net.take_requests();
    let bodies: Vec<(Option<String>, String)> = requests.iter().map(|r| (header(r, "Content-Type"), String::from_utf8(r.body.clone()).expect("UTF-8"))).collect();
    assert_eq!(
        bodies,
        [
            (Some("text/html;charset=UTF-8".to_string()), "<!DOCTYPE html><html><head><title>t</title></head><body>é</body></html>".to_string()),
            (Some("application/xml;charset=UTF-8".to_string()), r#"<?pi d?><r xmlns="urn:r" xmlns:ns1="urn:a" ns1:x="1"><!--a--b--></r>"#.to_string()),
            (Some("application/xml;charset=UTF-8".to_string()), String::new()),
            (Some("text/plain".to_string()), "<!DOCTYPE html><html><head><title>u</title></head><body></body></html>".to_string()),
        ]
    );
}

#[test]
fn navigator_has_the_network_values_and_send_beacon() {
    let mut h = page();
    let out = eval(&mut h, "return [navigator.onLine, navigator.cookieEnabled, navigator.language, navigator.languages, navigator.languages === navigator.languages, typeof navigator.userAgent];");
    assert_eq!(out, r#"[true,true,"en",["en"],true,"string"]"#);
    h.page.eval("globalThis.seen = []; addEventListener('offline', () => seen.push('offline ' + navigator.onLine)); ononline = () => seen.push('online ' + navigator.onLine); 0").unwrap();
    h.page.set_online(false);
    h.page.set_online(false);
    h.page.set_online(true);
    assert_eq!(eval(&mut h, "return seen;"), r#"["offline false","online true"]"#);

    h.net.respond("POST", &format!("{ORIGIN}/log"), ScriptedResponse::new(204, "", b""));
    h.net.respond("POST", &format!("{OTHER}/log"), ScriptedResponse::new(204, "", b""));
    let out = eval(&mut h, &format!("let bad = ''; try {{ navigator.sendBeacon('data:,x'); }} catch (e) {{ bad = e.name; }} return [navigator.sendBeacon('/log', 'left'), navigator.sendBeacon('{OTHER}/log', new URLSearchParams('a=1')), navigator.sendBeacon('/log'), bad];"));
    assert_eq!(out, r#"[true,true,true,"TypeError"]"#);
    h.settle();
    let requests = h.net.take_requests();
    let lines: Vec<String> = requests.iter().map(|r| format!("{} {} {}", r.method, r.url, String::from_utf8_lossy(&r.body))).collect();
    assert_eq!(lines, [format!("POST {ORIGIN}/log left"), format!("POST {OTHER}/log a=1"), format!("POST {ORIGIN}/log ")]);
    assert_eq!(header(&requests[0], "Content-Type").as_deref(), Some("text/plain;charset=UTF-8"));
    assert!(!h.page.is_loading());
}
