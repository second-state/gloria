//! The Cookie Store API: `HttpOnly` cookies, the events, the frames, and the attacks. The page `cookie-store.html` of
//! `crates/gloria-ref/tests/chrome` compares the operations with Chrome.

mod common;
mod policies;

use gloria::net::url::Url;
use policies::*;

const S: &str = "https://a.test";

fn secure(response: gloria::host::ScriptedResponse, files: &[(&str, gloria::host::ScriptedResponse)]) -> Harness {
    open(&format!("{S}/"), response, files)
}

/// Runs an async function in the page and gives its result as JSON.
fn run(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("globalThis.r = 'waits'; (async () => {{ {code} }})().then((v) => {{ r = JSON.stringify(v); }}, (e) => {{ r = e.name + ': ' + e.message; }}); 0")).unwrap_or_else(|e| panic!("{code}: {e}"));
    settle(h);
    h.page.eval("r").unwrap()
}

const EVENTS: &str = "globalThis.log = []; cookieStore.onchange = (e) => { for (const c of e.changed) log.push('+' + c.name + '=' + c.value); for (const c of e.deleted) log.push('-' + c.name); };";

#[test]
fn a_cookie_for_http_only_is_never_visible() {
    let mut h = secure(doc("").header("Set-Cookie", "h=1; HttpOnly").header("Set-Cookie", "v=2"), &[(&format!("{S}/x"), js("").header("Set-Cookie", "h=3; HttpOnly").header("Set-Cookie", "v=4"))]);
    h.page.eval(EVENTS).unwrap();
    assert_eq!(run(&mut h, "return (await cookieStore.getAll()).map((c) => c.name + c.value)"), r#"["v2"]"#);
    assert_eq!(run(&mut h, "return await cookieStore.get('h')"), "null");
    assert!(run(&mut h, "await cookieStore.set('h', '9')").starts_with("TypeError"));
    assert!(run(&mut h, "await cookieStore.delete('h')").starts_with("TypeError"));
    run(&mut h, "await fetch('/x')");
    assert_eq!(eval(&mut h, "return log"), r#"["+v=4"]"#);
    // A change of a visible cookie into one for HTTP only is a deletion for the script.
    let url = Url::parse(&format!("{S}/"), None).unwrap();
    let now = 0;
    h.page.cookies_mut().set_from_header("v=secret; HttpOnly", &url, &gloria::net::cookie::RequestContext::SAME_SITE, now, &|_| false);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return log"), r#"["+v=4","-v"]"#);
}

#[test]
fn the_store_is_there_only_in_a_secure_context() {
    let names = "return ['cookieStore', 'CookieStore', 'CookieChangeEvent'].map((n) => n in globalThis)";
    let mut h = page("", "", &[]);
    assert_eq!(eval(&mut h, names), "[false,false,false]");
    let mut h = secure(doc(""), &[]);
    assert_eq!(eval(&mut h, names), "[true,true,true]");
}

#[test]
fn a_frame_gets_only_the_cookies_of_its_document() {
    let frame = "<script>cookieStore.getAll().then((l) => l.map((c) => c.name).join(), (e) => e.name).then((t) => parent.postMessage([t, document.cookie], '*')); cookieStore.onchange = (e) => parent.postMessage('event ' + (e.changed[0] ?? e.deleted[0]).name, '*');</script>";
    let files = [("https://b.test/f", doc(frame).header("Set-Cookie", "b=1; SameSite=None; Secure").header("Set-Cookie", "strict=1; SameSite=Strict")), ("https://a.test/f", doc(frame))];
    let body = "<script>globalThis.got = []; onmessage = (e) => got.push([e.origin, e.data]);</script><iframe src='https://b.test/f'></iframe>";
    let mut h = secure(doc(body).header("Set-Cookie", "a=1"), &files);
    // Each way to the cookies of a document gives the same list, and a third-party document has only `SameSite=None` cookies.
    assert_eq!(eval(&mut h, "return got"), r#"[["https://b.test",["b","b=1"]]]"#);
    eval(&mut h, "got.length = 0; document.cookie = 'a=2'; return 0");
    assert_eq!(eval(&mut h, "return got"), "[]");
    // The window of another origin does not give its store.
    assert_eq!(eval(&mut h, "try { return String(frames[0].cookieStore); } catch (e) { return e.name; }"), r#""SecurityError""#);
    // A sandboxed document has no cookies, and no event.
    eval(&mut h, "got.length = 0; const f = document.createElement('iframe'); f.sandbox = 'allow-scripts'; f.src = '/f'; document.body.append(f); return 0");
    eval(&mut h, "document.cookie = 'a=3'; return 0");
    assert!(eval(&mut h, "return got").contains("\"SecurityError\""), "{}", eval(&mut h, "return got"));
    assert!(!eval(&mut h, "return got").contains("event"));
}

#[test]
fn a_document_that_went_away_gets_no_event() {
    let mut h = secure(doc(""), &[("https://a.test/next", doc("<script>globalThis.next = 1</script>"))]);
    h.page.eval(EVENTS).unwrap();
    h.page.eval("const f = document.body.appendChild(document.createElement('iframe')); globalThis.store = f.contentWindow.cookieStore; globalThis.CE = f.contentWindow.DOMException; store.onchange = () => log.push('frame'); cookieStore.set('a', '1'); f.remove(); 0").unwrap();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return log"), r#"["+a=1"]"#);
    assert!(run(&mut h, "await store.getAll()").starts_with("InvalidStateError"));
    assert!(run(&mut h, "await store.set('b', '1')").starts_with("InvalidStateError"));
    h.page.eval("cookieStore.set('c', '1'); location.href = '/next'; 0").unwrap();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [next, document.cookie]"), r#"[1,"a=1; c=1"]"#);
}

#[test]
fn an_expired_cookie_and_a_change_of_the_host_give_events() {
    let mut h = secure(doc(""), &[]);
    h.page.eval(EVENTS).unwrap();
    run(&mut h, "await cookieStore.set({ name: 'a', value: '1', maxAge: 2 }); await cookieStore.set('b', '2')");
    h.clock.advance(3000.0);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return log"), r#"["+a=1","+b=2","-a"]"#);
    h.page.cookies_mut().clear();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return log"), r#"["+a=1","+b=2","-a","-b"]"#);
}

#[test]
fn the_changes_of_a_page_have_no_effect_on_the_store() {
    let mut h = secure(doc("").header("Set-Cookie", "h=1; HttpOnly"), &[]);
    let attack = "const boom = () => { throw new Error('seen'); };
        Object.prototype.domain = 'evil.test'; Object.prototype.path = '/evil'; Object.prototype.name = 'evil';
        Object.defineProperty(Object.prototype, 'value', { set: boom, configurable: true });
        Array.prototype.map = boom; Array.prototype[Symbol.iterator] = boom; Map.prototype.get = boom; Map.prototype.set = boom; Promise.reject = boom; Promise.prototype.then = new Proxy(Promise.prototype.then, {});
        Event.prototype.constructor = boom; EventTarget.prototype.dispatchEvent = boom; CookieStore.prototype.get = boom;
        globalThis.got = []; cookieStore.addEventListener('change', (e) => got.push(e.changed[0].name + e.changed[0].path + e.isTrusted)); 0";
    h.page.eval(attack).unwrap();
    h.page.eval("cookieStore.set('a', '1'); 0").unwrap();
    settle(&mut h);
    h.page.eval("delete Object.prototype.value; cookieStore.getAll('a').then((l) => { got.push(l.length + l[0].value + l[0].domain); }); 0").unwrap();
    settle(&mut h);
    assert_eq!(h.page.eval("got.join()").unwrap(), "a/true,11null");
    // An event of a script is not trusted, and no object of a script is a store.
    let mut h = secure(doc(""), &[]);
    let code = "const out = []; const e = new CookieChangeEvent('change', { changed: [{ name: 'x', value: 'y' }] }); cookieStore.onchange = (e) => out.push(e.isTrusted + e.changed[0].name); cookieStore.dispatchEvent(e);
        for (const f of [() => CookieStore.prototype.getAll.call({}), () => CookieStore.prototype.set.call(Object.create(cookieStore), 'a', 'b')]) out.push(f() instanceof Promise);
        return out";
    assert_eq!(eval(&mut h, code), r#"["falsex",true,true]"#);
    assert!(run(&mut h, "await CookieStore.prototype.getAll.call({})").starts_with("TypeError"));
    assert_eq!(eval(&mut h, "return document.cookie"), r#""""#);
}

#[test]
fn a_getter_that_removes_the_frame_gets_an_error() {
    let mut h = secure(doc("<iframe></iframe>"), &[]);
    let code = "const f = document.querySelector('iframe'), store = f.contentWindow.cookieStore; return await store.set({ get name() { f.remove(); return 'a'; }, value: '1' })";
    assert!(run(&mut h, code).starts_with("InvalidStateError"));
    assert_eq!(eval(&mut h, "return document.cookie"), r#""""#);
}

#[test]
fn many_changes_have_a_limit() {
    let mut h = secure(doc(""), &[]);
    h.page.eval("globalThis.count = 0; cookieStore.onchange = () => { count++; }; 0").unwrap();
    h.page.eval("for (let i = 0; i < 3000; i++) document.cookie = 'a=' + i; 0").unwrap();
    settle(&mut h);
    let count: usize = h.page.eval("count").unwrap().parse().unwrap();
    assert!(count > 100 && count <= 1000, "{count}");
    // A listener that makes a change does not stop the page: each call of `pump` ends.
    h.page.eval("count = 0; cookieStore.onchange = () => { count++; document.cookie = 'a=x' + count; }; document.cookie = 'a=0'; 0").unwrap();
    for _ in 0..10 {
        h.page.pump();
    }
    let count: usize = h.page.eval("count").unwrap().parse().unwrap();
    assert!((5..=10).contains(&count), "{count}");
    // A loop of operations counts its steps.
    h.page.set_step_budget(2_000_000);
    assert!(h.page.eval("for (;;) cookieStore.getAll().catch(() => {});").is_err());
}
