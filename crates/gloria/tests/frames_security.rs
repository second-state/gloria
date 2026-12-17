//! The ways to bring a document of another origin into a frame. A page has one heap, and each document of a frame
//! is in it. A frame shows a document of another origin, and that document has its own realm. Each test is one way
//! to bring such a document into a frame. The test shows that the document loads, that its scripts change nothing
//! of the page, and that the page gets only the cross-origin window of the frame. `frames_cross_origin.rs` has the
//! attacks on that window. The last tests are the frames that the page does not load.
//!
//! The page is at `http://a.test`. The attacker is at `http://b.test`.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::page::Dialogs;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

/// The document of the attacker. Its scripts write to the page, and its resources are requests that a test can see.
const EVIL: &str = "<!doctype html><title>evil</title><body>
    <script>top.pwned = 'top'; parent.pwned = 'parent'; top.stolen = top.secret; top.document.title = 'pwned';</script>
    <script src='http://b.test/ran.js'></script><img src='http://b.test/ran.png'></body>";

/// A document of the page for a frame. It has a timer, so that a test can see that it stopped.
const INNER: &str = "<!doctype html><title>inner</title><body><p id=p>inner</p><script>var n = 0; setInterval(() => n++, 5);</script></body>";

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// A page at `http://a.test/` with a secret. `body` is the content of its `body` element.
fn page(body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let mut h = empty();
    let html = format!("<!doctype html><title>page</title><body><script>var secret = 'the secret of the page'; var loads = [];</script>{body}</body>");
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&html));
    h.net.respond("GET", &format!("{A}/inner"), ScriptedResponse::html(INNER));
    for url in [format!("{B}/evil"), format!("{A}:8080/evil"), "https://a.test/evil".to_string(), "http://sub.a.test/evil".to_string()] {
        h.net.respond("GET", &url, ScriptedResponse::html(EVIL));
        h.net.respond("POST", &url, ScriptedResponse::html(EVIL));
    }
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
    }
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

fn settle(h: &mut Harness) {
    for _ in 0..4 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// The URLs of the frames that the page did not load, from the events for the host.
fn blocked(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::FrameBlocked { url, .. } = e { Some(url) } else { None }).collect()
}

/// Checks that no script of the attacker changed the document of the page or read its secret.
fn assert_clean(h: &mut Harness) {
    assert_eq!(eval(h, "return [typeof pwned, typeof stolen, document.title, secret]"), r#"["undefined","undefined","page","the secret of the page"]"#);
}

/// Checks that the frame of the element with the id `f` shows a document of another origin: the page gets no
/// document, and the window that it gets is a cross-origin window.
fn assert_cross_origin(h: &mut Harness) {
    let out = eval(
        h,
        "const f = document.getElementById('f'), w = f.contentWindow;
         const name = (g) => { try { g(); return 'no error'; } catch (e) { return e.name; } };
         return [f.contentDocument, Object.getPrototypeOf(w), name(() => w.document), name(() => w.pwned), name(() => { w.secret = 1; }), w === window[0]];",
    );
    assert_eq!(out, r#"[null,null,"SecurityError","SecurityError","SecurityError",true]"#);
}

/// The origin of the document of a frame, and whether the script of the attacker ran in it.
fn frame_state(h: &mut Harness, index: usize) -> String {
    h.page.eval_in_frame(index, "origin + ' ' + document.title").unwrap()
}

/// Checks that the frame of the element with the id `f` shows nothing.
fn assert_empty_frame(h: &mut Harness) {
    assert_eq!(eval(h, "const f = document.getElementById('f'); return [f.contentWindow, f.contentDocument, window.length > 0 ? typeof window[0] : 'undefined']"), r#"[null,null,"undefined"]"#);
}

#[test]
fn src_with_another_origin() {
    let mut h = page(&format!("<iframe id=f src='{B}/evil' onload=\"loads.push('f')\"></iframe>"), &[]);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    assert_eq!(h.page.frame_stats().frames, 1);
    assert_eq!(frame_state(&mut h, 0), "http://b.test evil");
    assert_eq!(eval(&mut h, "return [loads, document.getElementById('f').getBoundingClientRect().width]"), r#"[["f"],304]"#);
    // The resources of the document are requests of its origin.
    assert!(h.net.requests().iter().any(|r| r.url == "http://b.test/ran.js"));
}

#[test]
fn another_port_or_another_scheme_is_another_origin() {
    let mut h = page(&format!("<iframe src='{A}:8080/evil'></iframe><iframe src='https://a.test/evil'></iframe><iframe src='http://sub.a.test/evil'></iframe><iframe src='//a.test./evil'></iframe><iframe id=ok src='http://A.TEST:80/inner'></iframe>"), &[("http://a.test./evil", ScriptedResponse::html(EVIL))]);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_eq!(h.page.frame_stats().frames, 5);
    assert_eq!(eval(&mut h, "return [0, 1, 2, 3].map((i) => { try { return typeof window[i].secret; } catch (e) { return e.name; } })"), r#"["SecurityError","SecurityError","SecurityError","SecurityError"]"#);
    for (i, origin) in ["http://a.test:8080", "https://a.test", "http://sub.a.test", "http://a.test."].iter().enumerate() {
        assert_eq!(frame_state(&mut h, i), format!("{origin} evil"));
    }
    // The same origin with another spelling is the origin of the page.
    assert_eq!(eval(&mut h, "return document.getElementById('ok').contentDocument.title"), r#""inner""#);
}

#[test]
fn a_redirect_to_another_origin() {
    // The page follows the redirect. The document has the origin of its last URL.
    let mut h = page("<iframe id=f src='/hop'></iframe>", &[(&format!("{A}/hop"), ScriptedResponse::redirect(302, &format!("{B}/evil")))]);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    assert_eq!(frame_state(&mut h, 0), "http://b.test evil");

    // The host follows the redirect: the response has the URL of the attacker, and the document has that origin.
    let mut h = page("<iframe id=f src='/hop'></iframe>", &[(&format!("{A}/hop"), ScriptedResponse::html(EVIL).at(&format!("{B}/evil")).header("Set-Cookie", "evil=1"))]);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    assert_eq!(frame_state(&mut h, 0), "http://b.test evil");
    // The frame has another site than the page: a cookie without `SameSite=None` is not stored.
    assert_eq!(h.page.cookies().serialize(true), gloria::net::cookie::CookieJar::new().serialize(true));

    // Two redirects: the first one stays in the origin.
    let mut h = page(
        "<iframe id=f src='/hop'></iframe>",
        &[(&format!("{A}/hop"), ScriptedResponse::redirect(301, "/hop2")), (&format!("{A}/hop2"), ScriptedResponse::redirect(307, &format!("{B}/evil")))],
    );
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
}

#[test]
fn a_script_of_the_frame_sets_its_location() {
    for code in [
        format!("location = '{B}/evil'"),
        format!("location.href = '{B}/evil'"),
        format!("location.replace('{B}/evil')"),
        format!("location.assign('{B}/evil')"),
        format!("document.location = '{B}/evil'"),
        format!("window.open('{B}/evil', '_self')"),
    ] {
        let mut h = page("<iframe id=f src='/inner'></iframe>", &[]);
        assert_eq!(eval(&mut h, "return document.getElementById('f').contentDocument.title"), r#""inner""#, "{code}");
        h.page.eval_in_frame(0, &code).unwrap();
        settle(&mut h);
        assert_eq!(blocked(&mut h), Vec::<String>::new(), "{code}");
        assert_clean(&mut h);
        assert_cross_origin(&mut h);
        assert_eq!(frame_state(&mut h, 0), "http://b.test evil", "{code}");
        // The old document went away: its timer does not run.
        assert_eq!(h.page.frame_stats().timers, 0, "{code}");
    }
}

#[test]
fn the_page_sets_src_after_a_load_and_keeps_the_old_window() {
    let mut h = page("<iframe id=f src='/inner'></iframe>", &[(&format!("{A}/probe"), ScriptedResponse::html("probe"))]);
    eval(&mut h, "const f = document.getElementById('f'); window.kept = f.contentWindow; window.keptDocument = f.contentDocument; return 0;");
    eval(&mut h, &format!("document.getElementById('f').src = '{B}/evil'; return 0;"));
    settle(&mut h);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    assert_eq!(h.page.frame_stats().timers, 0);
    // The window that the script kept is the window of the old document of the page. It is not the window of
    // the new document, and it does nothing: no timer, no request, no navigation.
    let n = eval(&mut h, "return kept.n");
    let out = eval(
        &mut h,
        "kept.setTimeout(() => { top.fired = 1; }, 0);
         kept.fetch('/probe').catch(() => {});
         kept.location.href = '/probe';
         return [kept.document === keptDocument, keptDocument.title, kept.location.pathname, kept !== window, kept.parent === kept, kept.top === kept, kept.frameElement];",
    );
    assert_eq!(out, r#"[true,"inner","",true,true,true,null]"#);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [typeof fired, kept.n]"), format!(r#"["undefined",{n}]"#));
    assert!(!h.net.requests().iter().any(|r| r.url.ends_with("/probe")));
    assert_cross_origin(&mut h);
    assert_eq!(frame_state(&mut h, 0), "http://b.test evil");
    // The frame loads a document of the page again.
    eval(&mut h, "document.getElementById('f').src = '/inner?2'; return 0;");
    h.net.respond("GET", &format!("{A}/inner?2"), ScriptedResponse::html(INNER));
    settle(&mut h);
    assert_eq!(eval(&mut h, "const w = document.getElementById('f').contentWindow; return [w.location.search, w !== kept, w.document !== keptDocument]"), r#"["?2",true,true]"#);
}

#[test]
fn a_link_in_the_frame() {
    let link = format!("<!doctype html><body><a id=l href='{B}/evil'>out</a><a id=named href='{B}/evil' target=kid>named</a></body>");
    let mut h = page("<iframe id=f name=kid src='/links'></iframe>", &[(&format!("{A}/links"), ScriptedResponse::html(&link))]);
    h.page.eval_in_frame(0, "document.getElementById('l').click()").unwrap();
    settle(&mut h);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);

    // A link of the page with the name of the frame as its target.
    let mut h = page(&format!("<iframe id=f name=kid src='/inner'></iframe><a id=l href='{B}/evil' target=kid>out</a>"), &[]);
    eval(&mut h, "document.getElementById('l').click(); return 0;");
    settle(&mut h);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    assert_eq!(frame_state(&mut h, 0), "http://b.test evil");
}

#[test]
fn a_form_in_the_frame() {
    let form = format!("<!doctype html><body><form id=get action='{B}/evil'><input name=q value=1></form><form id=post method=post action='{B}/evil'><input name=token value=private></form></body>");
    for id in ["get", "post"] {
        let mut h = page("<iframe id=f src='/forms'></iframe>", &[(&format!("{A}/forms"), ScriptedResponse::html(&form)), (&format!("{B}/evil?q=1"), ScriptedResponse::html(EVIL))]);
        h.page.eval_in_frame(0, &format!("document.getElementById('{id}').requestSubmit()")).unwrap();
        settle(&mut h);
        assert_eq!(blocked(&mut h).len(), 0, "{id}");
        // The form sends its values to the other origin, and the frame shows the response.
        assert!(h.net.requests().iter().any(|r| r.url.starts_with("http://b.test/evil") && r.method == if id == "get" { "GET" } else { "POST" }), "{id}");
        assert_clean(&mut h);
        assert_cross_origin(&mut h);
        assert_eq!(frame_state(&mut h, 0), "http://b.test evil", "{id}");
    }

    // A form of the page with the name of the frame as its target.
    let mut h = page(&format!("<iframe id=f name=kid src='/inner'></iframe><form id=fm method=post action='{B}/evil' target=kid><input name=token value=private></form>"), &[]);
    eval(&mut h, "document.getElementById('fm').submit(); return 0;");
    settle(&mut h);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
}

#[test]
fn window_open_with_the_name_of_the_frame() {
    let mut h = page("<iframe id=f name=kid src='/inner'></iframe>", &[]);
    // The result is the window of the document of the page that the frame shows now.
    assert_eq!(eval(&mut h, &format!("const w = window.open('{B}/evil', 'kid'); window.kept = w; return [w === document.getElementById('f').contentWindow, w.document.title];")), r#"[true,"inner"]"#);
    settle(&mut h);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    // The window that the script kept is the window of the old document. It is not the window of the attacker.
    assert_eq!(eval(&mut h, "return [kept.document.title, kept.parent === kept]"), r#"["inner",true]"#);
    // The same from a script of another frame.
    let mut h = page("<iframe id=f name=kid src='/inner'></iframe><iframe id=g src='/inner'></iframe>", &[]);
    h.page.eval_in_frame(1, &format!("window.open('{B}/evil', 'kid')")).unwrap();
    settle(&mut h);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    assert_eq!(h.page.frame_stats().frames, 2);
}

#[test]
fn a_refresh_to_another_origin() {
    let meta = format!("<!doctype html><title>meta</title><meta http-equiv=refresh content='0; url={B}/evil'><body>wait</body>");
    let mut h = page(
        "<iframe id=f src='/meta'></iframe><iframe id=g src='/header'></iframe>",
        &[(&format!("{A}/meta"), ScriptedResponse::html(&meta)), (&format!("{A}/header"), ScriptedResponse::html(INNER).header("Refresh", &format!("0; url={B}/evil")))],
    );
    h.clock.advance(1000.0);
    settle(&mut h);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    assert_eq!(h.page.frame_stats().frames, 2);
    assert_eq!([frame_state(&mut h, 0), frame_state(&mut h, 1)], ["http://b.test evil", "http://b.test evil"]);
}

#[test]
fn document_domain_does_not_change_the_origin() {
    // An assignment to `document.domain` changes nothing, and a document of a parent domain or of a child domain stays
    // a document of another origin. A name that is not a suffix of the host gives an error, as in Chrome.
    let mut h = page("<iframe id=f></iframe>", &[]);
    let out = eval(
        &mut h,
        "document.domain = 'a.test';
         const set = (name) => { try { document.domain = name; return 'no error'; } catch (e) { return e.name; } };
         return [document.domain, set('test'), set('sub.a.test'), set('a.test'), document.domain, origin];",
    );
    assert_eq!(out, r#"["a.test","SecurityError","SecurityError","no error","a.test","http://a.test"]"#);
    eval(&mut h, "document.getElementById('f').src = 'http://sub.a.test/evil'; return 0;");
    settle(&mut h);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    // The document of the child domain cannot take the domain of the page.
    assert_eq!(h.page.eval_in_frame(0, "document.domain = 'a.test'; var r; try { r = typeof parent.secret; } catch (e) { r = e.name; } document.domain + ' ' + r").unwrap(), "sub.a.test SecurityError");
}

#[test]
fn only_srcdoc_and_about_blank_get_the_origin_of_the_page() {
    let mut h = page(
        "<iframe id=doc srcdoc=\"<script>var seen = parent.secret; var where = origin;</script>\"></iframe><iframe id=blank src='about:blank'></iframe><iframe id=hash src='about:blank#x'></iframe>
         <iframe id=other src='about:config'></iframe><iframe id=view src='view-source:http://a.test/inner'></iframe><iframe id=file src='file:///etc/passwd'></iframe><iframe id=ftp src='ftp://a.test/inner'></iframe>",
        &[(&format!("{A}/data"), ScriptedResponse::new(200, "text/plain", b"data of the page"))],
    );
    assert_eq!(blocked(&mut h), ["about:config", "view-source:http://a.test/inner", "file:///etc/passwd", "ftp://a.test/inner"]);
    assert_clean(&mut h);
    let out = eval(
        &mut h,
        "const w = (id) => document.getElementById(id).contentWindow;
         return [w('doc').seen, w('doc').where, w('blank').origin, w('blank').parent.secret, w('hash').location.href, w('other'), w('view'), w('file'), w('ftp'), window.length];",
    );
    assert_eq!(out, r#"["the secret of the page","http://a.test","http://a.test","the secret of the page","about:blank#x",null,null,null,null,7]"#);
    assert_eq!(h.page.frame_stats().frames, 3);
    // A request of the `srcdoc` document is a request of the origin of the page.
    eval(&mut h, "document.getElementById('doc').contentWindow.eval(\"fetch('/data').then((r) => r.text()).then((t) => { window.text = t; })\"); return 0;");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.getElementById('doc').contentWindow.text"), r#""data of the page""#);
}

#[test]
fn a_data_url_and_a_blob_url() {
    let data = "data:text/html,<script>top.pwned = 1; parent.stolen = parent.secret;</script>";
    let mut h = page(&format!("<iframe id=f src=\"{data}\"></iframe><iframe id=g src='/inner'></iframe>"), &[]);
    // The document of a `data:` URL has an opaque origin.
    assert_clean(&mut h);
    assert_eq!(eval(&mut h, "return document.getElementById('f').contentDocument"), "null");
    // A frame of the page navigates to a `data:` URL: it has no access after that.
    eval(&mut h, "document.getElementById('g').contentWindow.location = document.getElementById('f').src; return 1");
    settle(&mut h);
    assert_clean(&mut h);
    assert_eq!(eval(&mut h, "return document.getElementById('g').contentDocument"), "null");
    let out = eval(
        &mut h,
        "document.getElementById('g').sandbox = 'allow-scripts';
         const blob = new Blob(['<script>top.pwned = 1; parent.stolen = parent.secret;</' + 'script>'], { type: 'text/html' });
         const url = URL.createObjectURL(blob);
         document.getElementById('g').src = url;
         return url.startsWith('blob:http://a.test/');",
    );
    assert_eq!(out, "true");
    settle(&mut h);
    // The sandbox gives the document of the `blob:` URL an opaque origin.
    assert!(blocked(&mut h).is_empty());
    assert_clean(&mut h);
    assert_eq!(eval(&mut h, "return document.getElementById('g').contentDocument"), "null");
}

struct CountDialogs(std::rc::Rc<std::cell::Cell<u32>>);

impl Dialogs for CountDialogs {
    fn alert(&mut self, _: &str) {
        self.0.set(self.0.get() + 1);
    }
    fn confirm(&mut self, _: &str) -> bool {
        self.0.set(self.0.get() + 1);
        true
    }
    fn prompt(&mut self, _: &str, _: &str) -> Option<String> {
        self.0.set(self.0.get() + 1);
        None
    }
}

#[test]
fn the_sandbox_attribute() {
    // Without `allow-same-origin` the document has an opaque origin: it does not read the page. Without
    // `allow-scripts` no script of the document runs.
    let mut h = page(
        "<iframe id=f sandbox src='/marked'></iframe><iframe sandbox='allow-scripts' src='/marked'></iframe><iframe sandbox='allow-same-origin' src='/marked'></iframe>
         <iframe sandbox='allow-scripts' srcdoc=\"<script>var ran = 1; top.pwned = 1</script>\"></iframe><iframe sandbox='allow-forms allow-popups'></iframe>",
        &[(&format!("{A}/marked"), ScriptedResponse::html("<!doctype html><script>var ran = 1; top.pwned = 'sandbox'; top.stolen = top.secret;</script>"))],
    );
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_cross_origin(&mut h);
    assert_eq!(h.page.frame_stats().frames, 5);
    let state: Vec<String> = (0..5).map(|i| h.page.eval_in_frame(i, "origin + ' ' + typeof ran").unwrap()).collect();
    assert_eq!(state, ["null undefined", "null number", "http://a.test undefined", "null number", "null undefined"]);
    // The page reads only the document that has its origin.
    assert_eq!(eval(&mut h, "return [...document.querySelectorAll('iframe')].map((f) => f.contentDocument === null)"), "[true,true,false,true,true]");

    // With `allow-scripts` and `allow-same-origin` the document is a document of the page. The other parts stay
    // in force: forms, dialogs, a new view, and a navigation of the page by a link.
    let inner = "<!doctype html><body><form id=fm action='/sent'><input name=q value=1></form><a id=up href='/away' target=_top>up</a>
         <script>var ran = parent.document.title.length; alert('x'); var answer = confirm('y'); open('/popup');</script></body>";
    let mut h = empty();
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    h.page.set_dialogs(Box::new(CountDialogs(count.clone())));
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html("<!doctype html><title>page</title><body><iframe id=f sandbox='allow-scripts allow-same-origin' src='/boxed'></iframe></body>"));
    h.net.respond("GET", &format!("{A}/boxed"), ScriptedResponse::html(inner));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [ran, answer]"), "[4,false]");
    assert_eq!(count.get(), 0);
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::OpenUrlRequest { .. })));
    h.page.eval_in_frame(0, "document.getElementById('fm').requestSubmit(); document.getElementById('up').click();").unwrap();
    settle(&mut h);
    assert!(!h.net.requests().iter().any(|r| r.url.contains("/sent") || r.url.contains("/away")));
    assert_eq!(h.page.url(), format!("{A}/"));
    // The attribute of a frame is also the attribute of the frames in it.
    assert_eq!(eval_frame(&mut h, 0, "const f = document.createElement('iframe'); document.body.append(f); f.contentWindow.alert('z'); return f.contentWindow.confirm('z');"), "false");
    assert_eq!(count.get(), 0);
}

#[test]
fn a_javascript_url_in_src() {
    // The script of a `javascript:` URL in `src` would run in the first document of the frame, which has the
    // origin of the page. The page does not run it: the frame shows `about:blank`.
    let mut h = page("<iframe id=f src=\"javascript:top.pwned = 1; '<p>made</p>'\"></iframe><iframe id=g src='/inner'></iframe>", &[]);
    assert_clean(&mut h);
    assert_eq!(eval(&mut h, "const d = document.getElementById('f').contentDocument; return [d.URL, d.body.childNodes.length]"), r#"["about:blank",0]"#);
    eval(&mut h, "document.getElementById('g').src = 'javascript:top.pwned = 2'; return 0;");
    settle(&mut h);
    assert_clean(&mut h);
    assert_eq!(eval(&mut h, "return document.getElementById('g').contentDocument.URL"), r#""about:blank""#);
    assert!(h.page.take_log().iter().any(|e| e.text.contains("does not run a javascript: URL")));
    assert_eq!(blocked(&mut h), Vec::<String>::new());
}

#[test]
fn a_frame_of_another_origin_in_a_frame_of_the_page() {
    let mid = format!("<!doctype html><title>mid</title><body><iframe id=in src='{B}/evil'></iframe><iframe id=data src=\"data:text/html,<script>top.pwned = 1</script>\"></iframe><iframe id=same src='/inner'></iframe></body>");
    let mut h = page("<iframe id=f src='/mid'></iframe>", &[(&format!("{A}/mid"), ScriptedResponse::html(&mid))]);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    let out = eval(
        &mut h,
        "const w = document.getElementById('f').contentWindow, d = w.document;
         return [d.title, Object.getPrototypeOf(d.getElementById('in').contentWindow), d.getElementById('in').contentDocument, d.getElementById('data').contentDocument, d.getElementById('same').contentDocument.title, w.length, typeof w[0], typeof w[2], w[2].top === window];",
    );
    assert_eq!(out, r#"["mid",null,null,null,"inner",3,"object","object",true]"#);
    assert_eq!(h.page.frame_stats().frames, 4);
    // The document of the attacker is two levels below the page. It reads no document above it.
    assert_eq!(h.page.eval_in_frame(1, "var r = []; for (const w of [parent, top]) { try { r.push(typeof w.secret, typeof w.document); } catch (e) { r.push(e.name); } } origin + ' ' + r").unwrap(), "http://b.test SecurityError,SecurityError");
    // The frame in the frame navigates to the attacker: only that frame changes.
    eval(&mut h, &format!("document.getElementById('f').contentWindow[2].location = '{B}/evil'; return 0;"));
    settle(&mut h);
    assert_eq!(blocked(&mut h), Vec::<String>::new());
    assert_clean(&mut h);
    assert_eq!(h.page.frame_stats().frames, 4);
    assert_eq!(eval(&mut h, "return document.getElementById('f').contentDocument.title"), r#""mid""#);
}

#[test]
fn a_response_forbids_a_frame() {
    let marked = "<!doctype html><title>marked</title><script>top.pwned = 'forbidden';</script>";
    let cases: [(&str, &[(&str, &str)], bool); 9] = [
        ("deny", &[("X-Frame-Options", "DENY")], false),
        ("deny-case", &[("x-frame-options", " deny ")], false),
        ("sameorigin", &[("X-Frame-Options", "SAMEORIGIN")], true),
        ("none", &[("Content-Security-Policy", "default-src 'self'; frame-ancestors 'none'")], false),
        ("self", &[("Content-Security-Policy", "frame-ancestors 'self'")], true),
        ("other", &[("Content-Security-Policy", "frame-ancestors http://other.test")], false),
        ("listed", &[("Content-Security-Policy", "frame-ancestors http://other.test http://a.test")], true),
        // `frame-ancestors` is used in place of `X-Frame-Options`.
        ("both", &[("Content-Security-Policy", "frame-ancestors 'self'"), ("X-Frame-Options", "DENY")], true),
        // Each policy must allow the frame.
        ("two", &[("Content-Security-Policy", "frame-ancestors 'self', frame-ancestors 'none'")], false),
    ];
    for (name, headers, loads) in cases {
        let mut response = ScriptedResponse::html(marked);
        for (header, value) in headers {
            response = response.header(header, value);
        }
        let mut h = page(&format!("<iframe id=f src='/{name}'></iframe>"), &[(&format!("{A}/{name}"), response)]);
        let state = eval(&mut h, "return [typeof pwned, document.getElementById('f').contentDocument === null]");
        assert_eq!(state, if loads { r#"["string",false]"# } else { r#"["undefined",true]"# }, "{name}");
        assert_eq!(blocked(&mut h).len(), if loads { 0 } else { 1 }, "{name}");
    }
}
