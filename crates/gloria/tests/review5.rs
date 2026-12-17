//! Review 5: the attack tests of an independent review.
//!
//! - Item 1: the `sandbox` attribute of `iframe` (the tests `i1_*`).
//! - Item 2: `navigator.sendBeacon` and `fetch` with `keepalive` (the tests `i2_*`).
//! - Item 3: the Rust checks of the internal functions `workerStart`, `blobHold`, `portLeave`, and `setSlot`
//!   (the tests `i3_*`).
//! - Item 4: the precision of the clocks that a script reads (the tests `i4_*`).
//!
//! The tests that showed a defect had `#[ignore = "defect: ..."]`. The defects are fixed, and each test stays as a
//! regression test. The pages of items 1 to 3 are at `http://a.test`, and the other origin is
//! `http://b.test`. The pages of item 4 are at `http://portal.test`.

mod common;

use common::{empty, Harness, ORIGIN, PLAIN};
use gloria::host::{Clock, FixedText, ManualClock, Network, NetworkEvent, Request, RequestId, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::navigate::PageEvent;
use gloria::net::cookie::RequestContext;
use gloria::net::url::Url;
use gloria::page::{Dialogs, Hosts, Page, Viewport};
use std::cell::RefCell;
use std::rc::Rc;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

// ==== Items 1 and 2: the helpers ====

/// `attempt(f)` gives the result of a function as text, or the name of the error that it throws.
const TOOLS: &str = "<script>function attempt(f) { try { return String(f()); } catch (e) { return 'throws ' + e.name; } }
var messages = []; addEventListener('message', (e) => messages.push(e.data));</script>";

fn doc(body: &str) -> String {
    format!("<!doctype html><title>doc</title><body>{TOOLS}{body}</body>")
}

fn html(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&doc(body))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn settle(h: &mut Harness) {
    for _ in 0..6 {
        h.clock.advance(20.0);
        h.settle();
    }
}

/// Gives the network of a harness the files of a test, and loads the page `http://a.test/` with a secret.
fn load(mut h: Harness, body: &str, files: &[(String, ScriptedResponse)]) -> Harness {
    h.net.respond("GET", &format!("{A}/"), html(&format!("<script>var secret = 'the secret of a';</script>{body}")));
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
        h.net.respond("POST", url, response.clone());
    }
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

fn page(body: &str, files: &[(String, ScriptedResponse)]) -> Harness {
    load(empty(), body, files)
}

fn file(path: &str, response: ScriptedResponse) -> (String, ScriptedResponse) {
    let url = if path.starts_with("http") { path.to_string() } else { format!("{A}{path}") };
    (url, response)
}

fn requested(h: &Harness, method: &str, url: &str) -> bool {
    h.net.requests().iter().any(|r| r.method == method && r.url == url)
}

fn header(request: &Request, name: &str) -> Option<String> {
    request.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

/// A host dialog that counts its calls and answers yes.
struct CountDialogs(Rc<RefCell<u32>>);

impl Dialogs for CountDialogs {
    fn alert(&mut self, _: &str) {
        *self.0.borrow_mut() += 1;
    }
    fn confirm(&mut self, _: &str) -> bool {
        *self.0.borrow_mut() += 1;
        true
    }
    fn prompt(&mut self, _: &str, _: &str) -> Option<String> {
        *self.0.borrow_mut() += 1;
        None
    }
}

// ==== Item 1: the sandbox attribute ====

/// The document that a frame loads after its parent changed the attribute. It records its origin and whether it
/// reads the page.
const WHERE: &str = "<script>var where = [origin, attempt(() => parent.secret)];</script>";

/// The page adds `sandbox` to a frame of its origin after the load, and then it navigates the frame through
/// `location`, not through `src`. The HTML Standard reads the attribute at each navigation of the frame
/// ("iframe sandboxing flag set", used by "create and initialize a Document object"). Gloria reads it only in
/// `load_frame`, which runs only when `src` or `srcdoc` changes: `install_frame_document` uses the old flags of
/// `FrameRec::sandbox`. The new document gets the origin of the page and reads the page.
#[test]
fn i1_sandbox_added_after_the_load_applies_to_a_navigation_through_location() {
    let mut h = page("<iframe id=f src='/inner'></iframe>", &[file("/inner", html("<p>inner</p>")), file("/next", html(WHERE))]);
    eval(&mut h, "const f = document.getElementById('f'); f.setAttribute('sandbox', 'allow-scripts'); f.contentWindow.location.href = '/next'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return where"), r#"["null","throws SecurityError"]"#);
}

/// The same defect without scripts in the frame: the page adds an empty `sandbox` attribute, and a link with a
/// `target` navigates the frame. The scripts of the new document must not run.
#[test]
fn i1_sandbox_added_after_the_load_applies_to_a_navigation_through_a_target() {
    let mut h = page(
        "<iframe id=f name=kid src='/inner'></iframe><a id=go href='/next' target=kid>go</a>",
        &[file("/inner", html("<p>inner</p>")), file("/next", html("<script>fetch('/ran');</script>")), file("/ran", ScriptedResponse::new(200, "text/plain", b"ran"))],
    );
    eval(&mut h, "document.getElementById('f').setAttribute('sandbox', ''); document.getElementById('go').click(); return 1");
    settle(&mut h);
    assert!(requested(&h, "GET", &format!("{A}/next")), "the frame did not navigate");
    assert!(!requested(&h, "GET", &format!("{A}/ran")), "a script ran in a frame whose element has an empty sandbox attribute");
}

/// The frame navigates itself (`location.reload()`) after the page added the attribute.
#[test]
fn i1_sandbox_added_after_the_load_applies_to_a_reload() {
    let mut h = page("<iframe id=f src='/next'></iframe>", &[file("/next", html(WHERE))]);
    assert_eq!(eval_frame(&mut h, 0, "return where"), r#"["http://a.test","the secret of a"]"#);
    eval(&mut h, "document.getElementById('f').setAttribute('sandbox', 'allow-scripts'); return 1");
    eval_frame(&mut h, 0, "location.reload(); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return where"), r#"["null","throws SecurityError"]"#);
}

/// The working path: a change of the attribute and of `src` together. The new document is sandboxed.
#[test]
fn i1_sandbox_and_src_changed_together() {
    let mut h = page("<iframe id=f src='/inner'></iframe>", &[file("/inner", html("<p>inner</p>")), file("/next", html(WHERE))]);
    eval(&mut h, "const f = document.getElementById('f'); f.sandbox = 'allow-scripts'; f.src = '/next'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return where"), r#"["null","throws SecurityError"]"#);
}

/// `allow-top-navigation-by-user-activation`: a click in the document of the page, outside of the frame, is not
/// an activation of the frame.
#[test]
fn i1_an_activation_of_the_page_is_not_an_activation_of_the_frame() {
    let inner = format!("{PLAIN}<p>box</p>");
    let mut h = page(
        &format!("{PLAIN}<button id=b style='width:100px;height:40px'>b</button><br><iframe id=f sandbox='allow-scripts allow-top-navigation-by-user-activation' src='/boxed' style='border:0;width:300px;height:100px'></iframe>"),
        &[file("/boxed", html(&inner)), file("/next", ScriptedResponse::html("<title>next</title>"))],
    );
    h.clock.advance(1000.0);
    h.click(20.0, 20.0);
    eval_frame(&mut h, 0, "top.location = '/next'; return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.title"), r#""doc""#);
}

/// The flags of a frame in a sandboxed frame are the union of the two attributes: the inner attribute cannot give
/// back a token that the outer attribute does not have.
#[test]
fn i1_an_inner_attribute_does_not_give_back_a_token() {
    let all = "allow-scripts allow-same-origin allow-popups allow-forms allow-modals allow-top-navigation allow-popups-to-escape-sandbox";
    let inner = format!("<iframe id=g sandbox='{all}' srcdoc=\"<form id=fm method=post action='http://a.test/post'></form><script>var out = [confirm('x'), origin]; open('http://a.test/popup'); document.getElementById('fm').submit(); top.location = 'http://a.test/next';</script>\"></iframe>");
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>", &[file("/boxed", html(&inner)), file("/post", html("")), file("/next", html(""))]);
    let count = Rc::new(RefCell::new(0));
    h.page.set_dialogs(Box::new(CountDialogs(count.clone())));
    h.page.take_events();
    h.net.take_requests();
    // The inner document runs again with the dialogs of the host.
    eval_frame(&mut h, 0, "const g = document.getElementById('g'); g.srcdoc = g.srcdoc + ' '; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 1, "return out"), r#"[false,"null"]"#);
    assert_eq!(*count.borrow(), 0);
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::OpenUrlRequest { .. })));
    assert!(h.net.requests().iter().all(|r| !r.url.ends_with("/post") && !r.url.ends_with("/next")), "{:?}", h.net.requests().iter().map(|r| &r.url).collect::<Vec<_>>());
}

/// `srcdoc`, `about:blank`, `data:`, and `blob:` frames in a sandboxed frame. Each one gets a new opaque
/// origin.
#[test]
fn i1_the_frames_of_a_sandboxed_document_have_opaque_origins() {
    let inner = "<iframe id=s srcdoc='<p>s</p>'></iframe><iframe id=e></iframe>
        <script>var mine = 'box'; var u = URL.createObjectURL(new Blob(['<p>blob</p>'], { type: 'text/html' }));
        for (const [id, src] of [['d', 'data:text/html,<p>data</p>'], ['b', u]]) { const f = document.createElement('iframe'); f.id = id; f.src = src; document.body.append(f); }</script>";
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>", &[file("/boxed", html(inner))]);
    settle(&mut h);
    let out = eval_frame(
        &mut h,
        0,
        "const s = document.getElementById('s'), e = document.getElementById('e');
         return [s.contentDocument, e.contentDocument, attempt(() => s.contentWindow.origin), attempt(() => frames[0].document), ...['d', 'b'].flatMap((id) => { const f = document.getElementById(id); return [f.contentDocument, attempt(() => f.contentWindow.document)]; }), messages]",
    );
    assert_eq!(out, r#"[null,null,"throws SecurityError","throws SecurityError",null,"throws SecurityError",null,"throws SecurityError",[]]"#);
    // The `srcdoc` document has no `attempt`.
    assert_eq!(eval_frame(&mut h, 1, "let v; try { v = parent.mine; } catch (e) { v = e.name; } return [document.body.textContent, origin, v]"), r#"["s","null","SecurityError"]"#);
    for (index, text) in [(3, "data"), (4, "blob")] {
        let out = eval_frame(&mut h, index, "let v; try { v = parent.mine; } catch (e) { v = e.name; } return [document.body.textContent, origin, v]");
        assert_eq!(out, format!(r#"["{text}","null","SecurityError"]"#));
    }
}

/// `allow-popups` without `allow-popups-to-escape-sandbox`: the HTML Standard gives the new view the flags of the
/// frame. Gloria has one view, and `PageEvent::OpenUrlRequest` has the URL only: the host cannot give the new view
/// the sandbox. The page does not send the request. It reports `PageEvent::FrameBlocked`, and `open()` gives `null`.
#[test]
fn i1_a_popup_of_a_sandboxed_frame_keeps_the_sandbox() {
    let mut h = page("<iframe id=f sandbox='allow-scripts allow-popups' src='/boxed'></iframe>", &[file("/boxed", html(""))]);
    h.page.take_events();
    assert_eq!(eval_frame(&mut h, 0, "return open('http://a.test/ugc')"), "null");
    settle(&mut h);
    let events = h.page.take_events();
    let popups: Vec<&String> = events.iter().filter_map(|e| if let PageEvent::OpenUrlRequest { url } = e { Some(url) } else { None }).collect();
    assert!(popups.is_empty(), "the host got {popups:?} without the sandbox flags of the frame");
    assert!(events.iter().any(|e| matches!(e, PageEvent::FrameBlocked { url, .. } if url == "http://a.test/ugc")), "{events:?}");
}

/// `allow-popups-to-escape-sandbox`: the new view has no sandbox, and the host gets the URL.
#[test]
fn i1_a_popup_that_escapes_the_sandbox_goes_to_the_host() {
    let mut h = page("<iframe id=f sandbox='allow-scripts allow-popups allow-popups-to-escape-sandbox' src='/boxed'></iframe>", &[file("/boxed", html(""))]);
    h.page.take_events();
    eval_frame(&mut h, 0, "open('http://a.test/ugc'); return 1");
    settle(&mut h);
    let events = h.page.take_events();
    assert!(events.iter().any(|e| matches!(e, PageEvent::OpenUrlRequest { url } if url == "http://a.test/ugc")), "{events:?}");
}

/// A sandbox without `allow-modals` forbids the dialog of `beforeunload` too (HTML Standard, "checking if
/// unloading is canceled": the prompt needs a document without the sandboxed modals flag).
#[test]
fn i1_beforeunload_of_a_sandbox_without_allow_modals_shows_no_dialog() {
    let inner = "<script>addEventListener('beforeunload', (e) => { e.preventDefault(); e.returnValue = 'stay'; });</script>";
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>", &[file("/boxed", html(inner)), file("/next", html(""))]);
    let count = Rc::new(RefCell::new(0));
    h.page.set_dialogs(Box::new(CountDialogs(count.clone())));
    // The user acts in the frame: the document has the sticky activation that the dialog needs.
    h.click(50.0, 50.0);
    eval_frame(&mut h, 0, "location.href = '/next'; return 1");
    settle(&mut h);
    eval(&mut h, "document.getElementById('f').src = '/next?2'; return 1");
    settle(&mut h);
    assert_eq!(*count.borrow(), 0, "the host showed the dialog of beforeunload for a sandbox without allow-modals");
}

/// The dialog of `beforeunload` needs the sticky activation of the document. With `allow-modals` and an action of
/// the user in the frame, the host shows it; without the action, the host does not show it.
#[test]
fn i1_beforeunload_needs_an_activation() {
    let inner = "<script>addEventListener('beforeunload', (e) => { e.preventDefault(); e.returnValue = 'stay'; });</script>";
    for click in [false, true] {
        let mut h = page("<iframe id=f sandbox='allow-scripts allow-modals' src='/boxed'></iframe>", &[file("/boxed", html(inner)), file("/next", html(""))]);
        let count = Rc::new(RefCell::new(0));
        h.page.set_dialogs(Box::new(CountDialogs(count.clone())));
        if click {
            h.click(50.0, 50.0);
        }
        eval_frame(&mut h, 0, "location.href = '/next'; return 1");
        settle(&mut h);
        assert_eq!(*count.borrow(), u32::from(click), "click: {click}");
    }
}

// ==== Item 2: sendBeacon and keepalive ====

fn set_cookie(h: &mut Harness, url: &str, value: &str) {
    let url = Url::parse(url, None).unwrap();
    let context = RequestContext { same_site: true, top_level_navigation: true, method: "GET" };
    assert!(h.page.cookies_mut().set_from_header(value, &url, &context, 1_700_000_000, &|_| false), "{value}");
}

/// The beacons of a test, in order.
fn beacons(h: &Harness, url: &str) -> Vec<Request> {
    h.net.requests().into_iter().filter(|r| r.url == url).collect()
}

/// A beacon to another origin with a type that is not CORS-safelisted needs a preflight. Without a good
/// preflight response the POST does not go.
#[test]
fn i2_a_beacon_with_json_to_another_origin_needs_a_preflight() {
    let mut h = page("", &[]);
    h.net.respond("OPTIONS", &format!("{B}/b"), ScriptedResponse::new(200, "text/plain", b""));
    h.net.respond("POST", &format!("{B}/b"), ScriptedResponse::new(204, "text/plain", b""));
    assert_eq!(eval(&mut h, "return navigator.sendBeacon('http://b.test/b', new Blob(['{}'], { type: 'application/json' }))"), "true");
    settle(&mut h);
    let sent: Vec<String> = beacons(&h, &format!("{B}/b")).iter().map(|r| r.method.clone()).collect();
    assert_eq!(sent, ["OPTIONS"]);
    // A Blob whose type a script changes after the call does not change the request.
    h.net.take_requests();
    eval(&mut h, "const b = new Blob(['{}'], { type: 'text/plain' }); Object.defineProperty(b, 'type', { value: 'application/json' }); navigator.sendBeacon('http://b.test/b', b); return 1");
    settle(&mut h);
    let sent = beacons(&h, &format!("{B}/b"));
    assert_eq!(sent.iter().map(|r| r.method.as_str()).collect::<Vec<_>>(), ["POST"]);
    assert_eq!(header(&sent[0], "Content-Type").as_deref(), Some("text/plain"));
}

/// A beacon with text to another origin: no preflight, the `Origin` header of the page, and only the cookies that
/// a cross-site POST gets.
#[test]
fn i2_a_beacon_to_another_site_sends_no_lax_cookie() {
    let mut h = page("", &[]);
    set_cookie(&mut h, &format!("{B}/"), "lax=1; SameSite=Lax");
    set_cookie(&mut h, &format!("{B}/"), "strict=1; SameSite=Strict");
    h.net.respond("POST", &format!("{B}/b"), ScriptedResponse::new(204, "text/plain", b""));
    eval(&mut h, "navigator.sendBeacon('http://b.test/b', 'data'); return 1");
    settle(&mut h);
    let sent = beacons(&h, &format!("{B}/b"));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "POST");
    assert_eq!(header(&sent[0], "Origin").as_deref(), Some(A));
    assert_eq!(header(&sent[0], "Content-Type").as_deref(), Some("text/plain;charset=UTF-8"));
    let cookie = header(&sent[0], "Cookie").unwrap_or_default();
    assert!(!cookie.contains("lax=1") && !cookie.contains("strict=1"), "{cookie}");
}

/// A beacon of a sandboxed frame of the page: the origin `null`, and no cookie of the page that needs the same
/// site. A beacon of a frame of another origin to the page: its own origin, and no such cookie.
#[test]
fn i2_beacons_of_a_sandboxed_frame_and_of_a_foreign_frame() {
    let mut h = empty();
    set_cookie(&mut h, &format!("{A}/"), "lax=1; SameSite=Lax");
    let mut h = load(
        h,
        &format!("<iframe sandbox='allow-scripts' src='/boxed'></iframe><iframe src='{B}/frame'></iframe>"),
        &[file("/boxed", html("<script>navigator.sendBeacon('http://a.test/beacon', 'boxed');</script>")), file(&format!("{B}/frame"), html("<script>navigator.sendBeacon('http://a.test/beacon', 'foreign');</script>")), file("/beacon", ScriptedResponse::new(204, "text/plain", b""))],
    );
    settle(&mut h);
    let sent = beacons(&h, &format!("{A}/beacon"));
    let mut seen: Vec<(String, Option<String>, bool)> = sent.iter().map(|r| (String::from_utf8_lossy(&r.body).to_string(), header(r, "Origin"), header(r, "Cookie").is_some_and(|c| c.contains("lax=1")))).collect();
    seen.sort();
    assert_eq!(seen, [("boxed".to_string(), Some("null".to_string()), false), ("foreign".to_string(), Some(B.to_string()), false)]);
}

/// A sandboxed frame without `allow-scripts` sends no beacon, also from an event handler attribute.
#[test]
fn i2_no_beacon_from_a_sandbox_without_scripts() {
    let inner = "<body onload=\"navigator.sendBeacon('/beacon', 'x')\"><img src='/missing.png' onerror=\"navigator.sendBeacon('/beacon', 'y')\">";
    let h = page("<iframe sandbox='allow-same-origin' src='/boxed'></iframe>", &[file("/boxed", html(inner)), file("/beacon", ScriptedResponse::new(204, "text/plain", b""))]);
    assert!(beacons(&h, &format!("{A}/beacon")).is_empty());
}

/// The page keeps `sendBeacon` and the navigator of a frame document of its origin. The frame then shows a
/// document of another origin. A call of the old function sends nothing, and it sends no cookie of the old
/// document.
#[test]
fn i2_the_beacon_of_a_document_that_went_away() {
    let mut h = empty();
    set_cookie(&mut h, &format!("{A}/"), "lax=1; SameSite=Lax");
    let mut h = load(h, "<iframe id=f src='/inner'></iframe>", &[file("/inner", html("")), file(&format!("{B}/frame"), html("")), file("/beacon", ScriptedResponse::new(204, "text/plain", b""))]);
    eval(&mut h, "window.old = document.getElementById('f').contentWindow.navigator; window.send = old.sendBeacon; document.getElementById('f').src = 'http://b.test/frame'; return 1");
    settle(&mut h);
    let out = eval(&mut h, "return [attempt(() => old.sendBeacon('http://a.test/beacon', 'old')), attempt(() => send.call(navigator, 'http://a.test/beacon', 'mixed'))]");
    settle(&mut h);
    let sent = beacons(&h, &format!("{A}/beacon"));
    // The call with the navigator of the page is a beacon of the page.
    let bodies: Vec<String> = sent.iter().map(|r| String::from_utf8_lossy(&r.body).to_string()).collect();
    assert!(!bodies.contains(&"old".to_string()), "{out} {bodies:?}");
}

/// The Beacon API: the body of the beacons that are not complete is at most 64 KiB. A larger body gives `false`
/// and no request. Gloria sends each beacon and gives `true`.
#[test]
fn i2_a_beacon_over_64_kib_gives_false() {
    let mut h = page("", &[file("/beacon", ScriptedResponse::new(204, "text/plain", b""))]);
    h.net.hold("POST", &format!("{A}/beacon"));
    let out = eval(&mut h, "const big = 'x'.repeat(40 * 1024); return [navigator.sendBeacon('/beacon', big), navigator.sendBeacon('/beacon', big), navigator.sendBeacon('/beacon', 'x'.repeat(65 * 1024))]");
    assert_eq!(out, "[true,false,false]");
}

/// The Fetch Standard: a `keepalive` request whose body makes the bodies of the open `keepalive` requests larger
/// than 64 KiB is a network error.
#[test]
fn i2_a_keepalive_fetch_over_64_kib_fails() {
    let mut h = page("", &[file("/k", ScriptedResponse::new(200, "text/plain", b"ok"))]);
    eval(&mut h, "window.got = null; fetch('/k', { method: 'POST', body: 'x'.repeat(65 * 1024), keepalive: true }).then(() => { got = 'sent'; }, (e) => { got = e.name; }); return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return got"), r#""TypeError""#);
}

/// A network that records the requests that the page cancels.
struct CancelNet {
    inner: ScriptedNetwork,
    started: Rc<RefCell<Vec<(RequestId, String)>>>,
    canceled: Rc<RefCell<Vec<RequestId>>>,
}

impl Network for CancelNet {
    fn start(&mut self, id: RequestId, request: Request) {
        self.started.borrow_mut().push((id, request.url.clone()));
        self.inner.start(id, request);
    }
    fn cancel(&mut self, id: RequestId) {
        self.canceled.borrow_mut().push(id);
        self.inner.cancel(id);
    }
    fn poll(&mut self) -> Option<(RequestId, NetworkEvent)> {
        self.inner.poll()
    }
}

/// A beacon that a document sends in `pagehide`, and a `keepalive` fetch, must outlive the document (Beacon API;
/// Fetch Standard, "keepalive"). Gloria cancels each request of a document that goes away (`Core::release`):
/// `keepalive` is read and not used.
#[test]
fn i2_a_beacon_in_pagehide_outlives_the_document() {
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let (started, canceled) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let network = CancelNet { inner: net.clone(), started: started.clone(), canceled: canceled.clone() };
    let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(network), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page_ = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let inner = "<script>addEventListener('pagehide', () => { navigator.sendBeacon('/beacon', 'bye'); fetch('/keep', { method: 'POST', body: 'bye', keepalive: true }); });</script>";
    let mut h = load(Harness { page: page_, net, clock }, "<iframe id=f src='/inner'></iframe>", &[file("/inner", html(inner)), file("/next", html("")), file("/beacon", ScriptedResponse::new(204, "text/plain", b"")), file("/keep", ScriptedResponse::new(204, "text/plain", b""))]);
    h.net.hold("POST", &format!("{A}/beacon"));
    h.net.hold("POST", &format!("{A}/keep"));
    eval(&mut h, "document.getElementById('f').src = '/next'; return 1");
    settle(&mut h);
    let ids: Vec<(RequestId, String)> = started.borrow().iter().filter(|(_, u)| u.ends_with("/beacon") || u.ends_with("/keep")).cloned().collect();
    assert_eq!(ids.len(), 2, "the document sent {ids:?} in pagehide");
    let canceled: Vec<String> = ids.iter().filter(|(id, _)| canceled.borrow().contains(id)).map(|(_, u)| u.clone()).collect();
    assert!(canceled.is_empty(), "the page canceled {canceled:?}");
}

/// The limit counts the requests that are not complete. A request that ends gives its bytes back, and a beacon
/// whose CORS preflight waits holds the bytes of its body.
#[test]
fn i2_the_keepalive_limit_counts_the_open_requests() {
    let mut h = page("", &[file("/beacon", ScriptedResponse::new(204, "text/plain", b""))]);
    h.net.respond("OPTIONS", &format!("{B}/b"), ScriptedResponse::new(200, "text/plain", b""));
    h.net.hold("POST", &format!("{A}/beacon"));
    assert_eq!(eval(&mut h, "return navigator.sendBeacon('/beacon', 'x'.repeat(40 * 1024))"), "true");
    assert_eq!(eval(&mut h, "return navigator.sendBeacon('/beacon', 'x'.repeat(40 * 1024))"), "false");
    h.net.release("POST", &format!("{A}/beacon"));
    settle(&mut h);
    h.net.hold("OPTIONS", &format!("{B}/b"));
    let out = eval(&mut h, "const big = new Blob(['x'.repeat(40 * 1024)], { type: 'application/json' }); return [navigator.sendBeacon('http://b.test/b', big), navigator.sendBeacon('/beacon', 'x'.repeat(40 * 1024))]");
    assert_eq!(out, "[true,false]");
}

/// The `keepalive` requests of the documents that went away have a limit for the page: a page that makes and drops
/// documents does not keep requests in the host without a limit. Each document of the frame sends a beacon of
/// 60 KiB in `pagehide`; the page keeps four of them (256 KiB) and cancels the others. Review 6 (item 3) added a
/// limit for one origin, one half of the limit of the page, so the documents alternate between two origins: each
/// origin keeps two beacons.
#[test]
fn i2_the_kept_requests_of_a_page_have_a_limit() {
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let (started, canceled) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let network = CancelNet { inner: net.clone(), started: started.clone(), canceled: canceled.clone() };
    let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(network), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page_ = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    let inner = "<script>addEventListener('pagehide', () => navigator.sendBeacon('/beacon', 'x'.repeat(60 * 1024)));</script>";
    let origin = |i: usize| if i % 2 == 0 { A } else { B };
    let mut files = vec![file("/beacon", ScriptedResponse::new(204, "text/plain", b"")), file(&format!("{B}/beacon"), ScriptedResponse::new(204, "text/plain", b""))];
    for i in 0..7 {
        files.push(file(&format!("{}/inner{i}", origin(i)), html(inner)));
    }
    let mut h = load(Harness { page: page_, net, clock }, "<iframe id=f src='/inner0'></iframe>", &files);
    h.net.hold("POST", &format!("{A}/beacon"));
    h.net.hold("POST", &format!("{B}/beacon"));
    for i in 1..7 {
        eval(&mut h, &format!("document.getElementById('f').src = '{}/inner{i}'; return 1", origin(i)));
        settle(&mut h);
    }
    let ids: Vec<RequestId> = started.borrow().iter().filter(|(_, u)| u.ends_with("/beacon")).map(|(id, _)| *id).collect();
    assert_eq!(ids.len(), 6);
    let kept = ids.iter().filter(|id| !canceled.borrow().contains(id)).count();
    assert_eq!(kept, 4);
}

// ==== Item 3: the Rust checks of the internal functions ====
//
// Review 5, item 3: the Rust checks of the internal functions `workerStart`, `blobHold`, `portLeave`, and
// `setSlot`, and of the functions of the same files that take a number of a worker or of an end.
//
// The page is at `http://a.test`.

const KIB: usize = 1024;
const MIB: usize = 1024 * 1024;

const I3_TOOLS: &str = "<script>var heard = []; function attempt(f) { try { return String(f()); } catch (e) { return 'throws ' + e.name; } }</script>";

fn i3_script(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/javascript", body.as_bytes())
}

fn i3_run(h: &mut Harness) {
    for _ in 0..30 {
        h.clock.advance(20.0);
        let pump = h.page.pump();
        let due = pump.next_timer.is_some_and(|t| t <= h.clock.now());
        if !pump.loading && !pump.needs_paint && !due {
            return;
        }
    }
}

/// A page at `http://a.test/` with this body. `/never.js` is a worker script whose response does not come.
fn i3_page(body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{I3_TOOLS}{body}</body>")));
    h.net.respond("GET", &format!("{A}/never.js"), i3_script(""));
    h.net.hold("GET", &format!("{A}/never.js"));
    h.page.navigate(&format!("{A}/"));
    i3_run(&mut h);
    h
}

fn i3_eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

// ---- portLeave ----

/// `portLeave` counts the messages that a port did not dispatch with `Charge::force`, before the message that
/// moves the port goes. If the bindings throw between `portLeave` and `workerPost` (here: `JSON.stringify` of
/// the message is longer than the longest string), the end stays in the hub with its messages until the next
/// `sweep_ends` in `pump`. One task can do this many times: the budget of the messages then holds many times
/// its limit, and the Rust copies stay after the collector frees the copies in the heap.
#[test]
fn i3_port_leave_orphans_go_over_the_message_limit() {
    let mut h = i3_page("");
    h.page.set_heap_limit(64 * MIB);
    h.page.set_message_limit(1000 * KIB);
    // With a heap limit of 64 MiB, the longest string has 4 Mi code units. Its JSON text is longer.
    let code = "globalThis.w = new Worker('/never.js'); const big = 'a'.repeat(4 * 1024 * 1024); const names = [];
        for (let i = 0; i < 10; i++) {
          const c = new MessageChannel();
          c.port1.postMessage(new ArrayBuffer(900 * 1024));
          names.push(attempt(() => w.postMessage(big, [c.port2])));
        }
        names[0] + ' ' + new Set(names).size";
    assert_eq!(i3_eval(&mut h, code), "throws RangeError 1");
    let held = h.page.message_memory();
    // The fix keeps the budget at or below its limit.
    assert!(held <= 1000 * KIB, "the messages that wait hold {held} bytes; the limit is {}", 1000 * KIB);
    // The bindings make the text before a port moves: no port left the page for the messages that did not go.
    assert_eq!(held, 0);
    assert_eq!(h.page.worker_stats().port_ends, 0);
}

/// The same attack, measured after the next `pump`: the sweep of the ends gives the bytes back. This shows that
/// the defect above lasts until the end of the task only. It passes now.
#[test]
fn i3_port_leave_orphans_go_away_at_the_next_pump() {
    let mut h = i3_page("");
    h.page.set_heap_limit(64 * MIB);
    h.page.set_message_limit(1000 * KIB);
    let code = "globalThis.w = new Worker('/never.js'); const big = 'a'.repeat(4 * 1024 * 1024);
        for (let i = 0; i < 4; i++) { const c = new MessageChannel(); c.port1.postMessage(new ArrayBuffer(900 * 1024)); attempt(() => w.postMessage(big, [c.port2])); }
        0";
    i3_eval(&mut h, code);
    i3_run(&mut h);
    assert_eq!(h.page.message_memory(), 0);
    assert_eq!(h.page.worker_stats().port_ends, 0);
}

/// A port with messages that it did not dispatch goes to a worker; the message that moves it does not fit.
/// Nothing stays, and the port of the page learns that its other port closed.
#[test]
fn i3_port_leave_with_a_full_budget_leaves_nothing() {
    let mut h = i3_page("");
    h.page.set_message_limit(100 * KIB);
    let code = "globalThis.w = new Worker('/never.js'); const c = new MessageChannel();
        for (let i = 0; i < 4; i++) c.port1.postMessage(new ArrayBuffer(90 * 1024));
        attempt(() => w.postMessage(0, [c.port2]))";
    assert_eq!(i3_eval(&mut h, code), "throws QuotaExceededError");
    assert_eq!(h.page.message_memory(), 0);
    i3_run(&mut h);
    assert_eq!(h.page.worker_stats().port_ends, 0);
}

// ---- workerStart ----

/// The host follows a redirect itself and reports a URL of another origin. The bindings must not give that URL to
/// `workerStart`: the worker would get it as its URL, and its requests would use it. Rust does not check the URL
/// (`js/worker.rs`, `worker_start`); the check is in `net.js` only.
#[test]
fn i3_worker_start_with_a_redirect_to_another_origin() {
    let mut h = i3_page("");
    h.net.respond("GET", &format!("{A}/w.js"), i3_script("postMessage(location.href + ' ' + self.origin)").at(&format!("{B}/w.js")));
    i3_eval(&mut h, "globalThis.w = new Worker('/w.js'); w.onmessage = (e) => heard.push(e.data); w.onerror = () => heard.push('error'); 0");
    i3_run(&mut h);
    assert_eq!(i3_eval(&mut h, "heard.join()"), "error");
    assert_eq!(h.page.worker_stats().started, 0);
}

/// A worker of a `blob:` URL of its owner has the URL of the Blob and the origin of the owner.
#[test]
fn i3_worker_start_of_a_blob_url_keeps_the_origin_of_the_owner() {
    let mut h = i3_page("");
    let code = "const u = URL.createObjectURL(new Blob(['postMessage(self.origin)'], { type: 'text/javascript' }));
        globalThis.w = new Worker(u); w.onmessage = (e) => heard.push(e.data); 0";
    i3_eval(&mut h, code);
    i3_run(&mut h);
    assert_eq!(i3_eval(&mut h, "heard.join()"), A);
}

// ---- The numbers of workers and of ends ----

/// A same-origin frame calls the methods of its own `Worker` class with a `Worker` object of the page. The
/// private names of the two classes differ, so the call throws, and the worker of the page gets no message.
#[test]
fn i3_worker_methods_of_another_realm_do_not_reach_the_worker() {
    let mut h = i3_page("<iframe src='/frame'></iframe>");
    h.net.respond("GET", &format!("{A}/frame"), ScriptedResponse::html("<!doctype html><body></body>"));
    h.net.respond("GET", &format!("{A}/echo.js"), i3_script("onmessage = (e) => postMessage(e.data)"));
    i3_run(&mut h);
    i3_eval(&mut h, "globalThis.w = new Worker('/echo.js'); w.onmessage = (e) => heard.push(e.data); 0");
    i3_run(&mut h);
    let code = "const W = frames[0].Worker; [attempt(() => W.prototype.postMessage.call(w, 'frame')), attempt(() => W.prototype.terminate.call(w))].join()";
    assert_eq!(i3_eval(&mut h, code), "throws TypeError,throws TypeError");
    i3_eval(&mut h, "w.postMessage('page'); 0");
    i3_run(&mut h);
    assert_eq!(i3_eval(&mut h, "heard.join()"), "page");
}

/// A port that went to a worker and came back works, and a closed port does nothing.
#[test]
fn i3_port_round_trip_and_close() {
    let mut h = i3_page("");
    h.net.respond("GET", &format!("{A}/back.js"), i3_script("onmessage = (e) => { const p = e.ports[0]; postMessage('ok', [p]); }"));
    let code = "globalThis.w = new Worker('/back.js'); globalThis.c = new MessageChannel();
        w.onmessage = (e) => { globalThis.back = e.ports[0]; back.onmessage = (m) => heard.push(m.data); c.port1.postMessage('x'); };
        w.postMessage(0, [c.port2]); 0";
    i3_eval(&mut h, code);
    i3_run(&mut h);
    i3_run(&mut h);
    assert_eq!(i3_eval(&mut h, "heard.join()"), "x");
    i3_eval(&mut h, "back.close(); c.port1.postMessage('y'); 0");
    i3_run(&mut h);
    assert_eq!(i3_eval(&mut h, "heard.join()"), "x");
}

// ---- blobHold ----

/// The bindings compute the size for `blobHold` from the bytes that they copied. A part whose length changes
/// after the conversion, a Blob of a Blob, and a slice count their bytes.
#[test]
fn i3_blob_hold_counts_the_bytes_that_the_blob_keeps() {
    let mut h = i3_page("");
    h.page.set_blob_limit(1000 * KIB);
    let code = "globalThis.keep = []; const out = [];
        out.push(attempt(() => { keep.push(new Blob([new ArrayBuffer(600 * 1024)])); }));
        out.push(attempt(() => { keep.push(new Blob([keep[0]])); }));
        out.push(attempt(() => { keep.push(keep[0].slice(0, 500 * 1024)); }));
        out.push(attempt(() => { keep.push(new File([keep[0]], 'n')); }));
        out.join()";
    assert_eq!(i3_eval(&mut h, code), "undefined,throws RangeError,throws RangeError,throws RangeError");
    let held = h.page.blob_memory();
    assert!((600 * KIB..=1000 * KIB).contains(&held), "{held}");
}

/// A worker counts its Blob objects in the budget of the page.
#[test]
fn i3_blob_hold_in_a_worker_counts_for_the_page() {
    let mut h = i3_page("");
    h.page.set_blob_limit(1000 * KIB);
    h.net.respond(
        "GET",
        &format!("{A}/blob.js"),
        i3_script("const keep = []; let r = ''; try { for (let i = 0; i < 10; i++) keep.push(new Blob([new ArrayBuffer(300 * 1024)])); } catch (e) { r = e.name; } postMessage(keep.length + r);"),
    );
    i3_eval(&mut h, "globalThis.w = new Worker('/blob.js'); w.onmessage = (e) => heard.push(e.data); 0");
    i3_run(&mut h);
    assert_eq!(i3_eval(&mut h, "heard.join()"), "3RangeError");
    let held = h.page.blob_memory();
    assert!(held <= 1000 * KIB, "{held}");
}

// ---- setSlot ----

/// `indeterminate` writes slot 9 of `this` after a check that `this` is an element. A script gives it other
/// objects and other elements: the other slots of a node keep their values.
#[test]
fn i3_set_slot_checks_this() {
    let mut h = i3_page("<canvas id=c width=4 height=4></canvas>");
    let code = "const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'indeterminate').set;
        const get = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'indeterminate').get;
        const c = document.getElementById('c'); const x = c.getContext('2d');
        const out = [attempt(() => set.call(Object.prototype, true)), attempt(() => set.call(document, true)), attempt(() => set.call({}, true)), attempt(() => set.call(document.createTextNode('t'), true))];
        out.push(attempt(() => set.call(c, true)));
        out.push(String(get.call(c)));
        out.push(String(c.getContext('2d') === x));
        x.fillStyle = 'red'; x.fillRect(0, 0, 4, 4);
        out.push(String(x.getImageData(0, 0, 1, 1).data[0]));
        out.join()";
    assert_eq!(i3_eval(&mut h, code), "throws TypeError,throws TypeError,throws TypeError,throws TypeError,undefined,true,true,255");
}

// ==== Item 4: the precision of the clocks ====
//
// Review 5, item 4: the precision of the clocks that a script reads.
//
// The HTML Standard and High Resolution Time coarsen each time that a script reads: a document that is not
// cross-origin isolated gets at most a resolution of 100 microseconds (High Resolution Time, "coarsen time").
// Each test sets the clocks to a time with a fraction below 100 microseconds (1000.123456 ms). A clock with the
// correct resolution gives a multiple of 0.1 ms. A clock that gives the fraction leaks the time of the host.

/// The time that the tests add to the clocks after the load. It has a fraction of 23.456 microseconds.
const I4_FINE: f64 = 1000.123456;

/// The wall clock of the engine (`Date`, `Temporal.Now`): 2026-01-01T00:00:00Z plus the time of the manual clock,
/// in nanoseconds.
struct I4Wall(ManualClock);

impl gloria_js::clock::Clock for I4Wall {
    fn now(&self) -> i128 {
        1_767_225_600_000_000_000 + (self.0.now() * 1_000_000.0).round() as i128
    }
    fn time_zone(&self) -> String {
        "UTC".into()
    }
}

/// A page at `http://portal.test/` whose two clocks follow the manual clock. The clock moves by `I4_FINE` after
/// the load.
fn i4_page(html: &str) -> Harness {
    let mut h = empty();
    let wall = h.clock.clone();
    h.page.set_engine_setup(Box::new(move |engine| engine.set_clock(Box::new(I4Wall(wall.clone())))));
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(html));
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    h.clock.advance(I4_FINE);
    h
}

fn i4_eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The value of an expression as a number.
fn i4_num(h: &mut Harness, expression: &str) -> f64 {
    let text = i4_eval(h, &format!("String({expression})"));
    text.parse().unwrap_or_else(|_| panic!("{expression} gives {text}"))
}

/// True if a time in milliseconds is a multiple of 0.1 ms.
fn i4_coarse(ms: f64) -> bool {
    (ms * 10.0 - (ms * 10.0).round()).abs() < 1e-6
}

/// Pumps the page until it has no work that is due.
fn i4_run(h: &mut Harness) {
    for _ in 0..200 {
        let pump = h.page.pump();
        let due = pump.next_timer.is_some_and(|t| t <= h.clock.now());
        if !pump.loading && !pump.needs_paint && !due {
            return;
        }
    }
    panic!("the page did not come to rest");
}

const I4_BLANK: &str = "<!doctype html><title>t</title><body></body>";

// ---- The document of the page ----

#[test]
fn i4_performance_now_is_coarse() {
    let mut h = i4_page(I4_BLANK);
    let t = i4_num(&mut h, "performance.now()");
    assert!(i4_coarse(t), "performance.now() gives {t}: the clock of the host with full precision");
}

#[test]
fn i4_performance_time_origin_is_coarse() {
    let mut h = i4_page(I4_BLANK);
    let t = i4_num(&mut h, "performance.timeOrigin");
    assert!(i4_coarse(t), "performance.timeOrigin gives {t}");
}

#[test]
fn i4_performance_time_origin_is_constant() {
    let mut h = i4_page(I4_BLANK);
    let a = i4_num(&mut h, "performance.timeOrigin");
    h.clock.advance(0.6);
    let b = i4_num(&mut h, "performance.timeOrigin");
    assert_eq!(a, b, "performance.timeOrigin is the time origin of the document; it must not change");
}

#[test]
fn i4_event_time_stamp_is_coarse() {
    let mut h = i4_page(I4_BLANK);
    let t = i4_num(&mut h, "new Event('x').timeStamp");
    assert!(i4_coarse(t), "event.timeStamp gives {t}");
}

#[test]
fn i4_animation_frame_time_is_coarse() {
    let mut h = i4_page(I4_BLANK);
    i4_eval(&mut h, "window.frameTime = -1; requestAnimationFrame((t) => { frameTime = t; }); 0");
    i4_run(&mut h);
    let t = i4_num(&mut h, "frameTime");
    assert!(t >= 0.0, "the callback ran");
    assert!(i4_coarse(t), "the callback of requestAnimationFrame gets {t}");
}

#[test]
fn i4_performance_mark_is_coarse() {
    let mut h = i4_page(I4_BLANK);
    let start = i4_num(&mut h, "performance.mark('a').startTime");
    h.clock.advance(0.000_7);
    let duration = i4_num(&mut h, "performance.measure('m', 'a').duration");
    assert!(i4_coarse(start), "performance.mark gives the start time {start}");
    assert!(i4_coarse(duration), "performance.measure gives the duration {duration}: 0.7 microseconds are visible");
}

#[test]
fn i4_idle_time_remaining_is_coarse() {
    let mut h = i4_page(I4_BLANK);
    i4_eval(&mut h, "window.left = -1; requestIdleCallback((d) => { left = d.timeRemaining(); }); 0");
    h.clock.advance(0.012_345);
    i4_run(&mut h);
    let t = i4_num(&mut h, "left");
    assert!(t >= 0.0, "the callback ran");
    assert!(i4_coarse(t), "timeRemaining() gives {t}");
}

#[test]
fn i4_transition_cancel_elapsed_time_is_coarse() {
    let mut h = i4_page("<!doctype html><style>#a{width:10px;height:10px;transition:width 10s linear}#a.big{width:500px}</style><div id=a></div>
        <script>window.elapsed = -1; document.addEventListener('transitioncancel', (e) => { elapsed = e.elapsedTime; });</script>");
    i4_eval(&mut h, "document.getElementById('a').className = 'big'; 0");
    h.page.pump();
    h.clock.advance(I4_FINE);
    h.page.pump();
    i4_eval(&mut h, "document.getElementById('a').className = ''; 0");
    i4_run(&mut h);
    let seconds = i4_num(&mut h, "elapsed");
    assert!(seconds > 0.0, "the transition was canceled while it ran");
    assert!(i4_coarse(seconds * 1000.0), "elapsedTime gives {seconds} s");
}

#[test]
fn i4_transition_sample_time_is_coarse() {
    // 33554432 px, the largest length, in 335.54432 s: one pixel is 10 microseconds of the clock.
    let mut h = i4_page("<!doctype html><style>#a{width:0px;height:10px;transition:width 335.54432s linear}#a.big{width:33554432px}</style><div id=a></div>");
    i4_eval(&mut h, "document.getElementById('a').className = 'big'; 0");
    h.page.pump();
    h.clock.advance(1.234_56);
    h.page.pump();
    let width = i4_eval(&mut h, "getComputedStyle(document.getElementById('a')).width");
    let px: f64 = width.trim_end_matches("px").parse().unwrap();
    // 100 px of the width are 1 ms of the clock: a sample time with a resolution of 0.1 ms gives a multiple of 10 px.
    assert!((px / 10.0 - (px / 10.0).round()).abs() < 1e-3, "the width {width} shows the time of the sample with a resolution below 0.1 ms");
}

#[test]
fn i4_timers_do_not_make_a_fine_clock() {
    // 999 timers with delays of 0.001 ms to 0.999 ms. The number of timers that ran at the next task tells the
    // time of the clock of the host with a resolution of one microsecond. The delay of a timer is a `long` (HTML
    // Standard, `setTimeout`): each of these timers has the delay 0, and all of them run.
    // The review had 1000 timers and expected 1000: the last delay is 1000 / 1000 = 1 ms, a `long` of 1, and that
    // timer must not run 0.1234 ms later. The fix of the test stops the loop at 999.
    let mut h = i4_page(I4_BLANK);
    i4_eval(&mut h, "window.ran = 0; for (let k = 1; k < 1000; k++) setTimeout(() => { ran++; }, k / 1000); 0");
    h.clock.advance(0.123_4);
    h.page.pump();
    let ran = i4_num(&mut h, "ran");
    assert_eq!(ran, 999.0, "{ran} timers of 999 ran: the count gives the clock in microseconds");
}

#[test]
fn i4_abort_signal_timeout_does_not_make_a_fine_clock() {
    let mut h = i4_page(I4_BLANK);
    i4_eval(&mut h, "window.fired = []; for (let k = 1; k <= 10; k++) AbortSignal.timeout(k / 100).onabort = () => fired.push(k); 0");
    h.clock.advance(0.055);
    h.page.pump();
    let fired = i4_eval(&mut h, "fired.length");
    // The argument is an `unsigned long long` with [EnforceRange] (DOM Standard): 0.01 to 0.1 become 0.
    assert_eq!(fired, "10", "{fired} of 10 signals were aborted: the count gives the clock in 10 microseconds");
}

/// The conversions of the delays: `setTimeout` uses ToInt32 (2^32 + 1 is 1, and a negative delay is 0), and
/// `AbortSignal.timeout` throws a TypeError for a value that is not an integer from 0 to 2^53 - 1.
#[test]
fn i4_the_delays_are_whole_milliseconds() {
    let mut h = i4_page(I4_BLANK);
    i4_eval(&mut h, "window.ran = []; setTimeout(() => ran.push('wrap'), 2 ** 32 + 1); setTimeout(() => ran.push('negative'), -5); setTimeout(() => ran.push('late'), 2 ** 31 - 1); 0");
    h.clock.advance(0.5);
    h.page.pump();
    assert_eq!(i4_eval(&mut h, "ran.join()"), "negative");
    h.clock.advance(1.0);
    h.page.pump();
    assert_eq!(i4_eval(&mut h, "ran.join()"), "negative,wrap");
    let code = "const t = (v) => { try { AbortSignal.timeout(v); return 'ok'; } catch (e) { return e.name; } }; [t(-1), t(NaN), t(Infinity), t(2 ** 53), t(0.5)].join()";
    assert_eq!(i4_eval(&mut h, code), "TypeError,TypeError,TypeError,TypeError,ok");
}

/// `performance.timeOrigin` and `performance.now()` together give the wall clock, with a precision of 0.1 ms.
#[test]
fn i4_time_origin_and_now_give_the_wall_clock() {
    let mut h = i4_page(I4_BLANK);
    let sum = i4_num(&mut h, "performance.timeOrigin + performance.now()");
    let wall = 1_767_225_600_000.0 + h.clock.now();
    assert!((sum - wall).abs() <= 0.2, "timeOrigin + now() is {sum}; the wall clock is {wall}");
}

#[test]
fn i4_date_now_has_milliseconds_only() {
    let mut h = i4_page(I4_BLANK);
    let t = i4_num(&mut h, "Date.now()");
    assert_eq!(t.fract(), 0.0);
    assert_eq!(t, 1_767_225_601_000.0, "Date.now() floors the wall clock to a millisecond");
    let t = i4_num(&mut h, "new Date().getTime()");
    assert_eq!(t.fract(), 0.0);
    assert_eq!(i4_num(&mut h, "new Date().getMilliseconds()"), 0.0);
}

#[test]
fn i4_temporal_now_is_coarse() {
    let mut h = i4_page(I4_BLANK);
    let ns = i4_eval(&mut h, "Temporal.Now.instant().epochNanoseconds.toString()");
    let ns: i128 = ns.parse().unwrap();
    assert_eq!(ns % 100_000, 0, "Temporal.Now.instant() gives {ns} ns: the fraction below 100 microseconds is visible");
}

#[test]
fn i4_temporal_plain_time_is_coarse() {
    let mut h = i4_page(I4_BLANK);
    // The review expected "0,0", a precision of 1 ms. The precision of the clocks of the page is 0.1 ms (High
    // Resolution Time, "coarsen time"; owner decision): the time 1000.123456 ms gives 1000.1 ms, thus 100
    // microseconds and no nanoseconds. The edges of the steps move by up to 0.1 ms (review 6, item 6; `script_time`),
    // so the time is 1000.0 ms or 1000.1 ms.
    let parts = i4_eval(&mut h, "const t = Temporal.Now.plainTimeISO('UTC'); [t.microsecond, t.nanosecond].join()");
    assert!(parts == "100,0" || parts == "0,0", "Temporal.Now.plainTimeISO() gives the microseconds and the nanoseconds {parts}");
}

#[test]
fn i4_performance_timing_has_milliseconds_only() {
    let mut h = i4_page(I4_BLANK);
    let t = i4_num(&mut h, "performance.timing.navigationStart");
    assert_eq!(t.fract(), 0.0, "performance.timing gives {t}");
}

// ---- A frame of another origin ----

const I4_B: &str = "http://b.test";

fn i4_frame() -> Harness {
    let mut h = empty();
    let wall = h.clock.clone();
    h.page.set_engine_setup(Box::new(move |engine| engine.set_clock(Box::new(I4Wall(wall.clone())))));
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html><body><iframe src='{I4_B}/frame'></iframe></body>")));
    h.net.respond("GET", &format!("{I4_B}/frame"), ScriptedResponse::html(I4_BLANK));
    h.page.navigate(&format!("{ORIGIN}/"));
    for _ in 0..4 {
        h.settle();
    }
    h.clock.advance(I4_FINE);
    let origin = h.page.eval_in_frame(0, "location.origin").unwrap();
    assert_eq!(origin, I4_B, "the frame shows the document of the other origin");
    h
}

fn i4_frame_num(h: &mut Harness, expression: &str) -> f64 {
    let text = h.page.eval_in_frame(0, &format!("String({expression})")).unwrap_or_else(|e| panic!("{expression}: {e}"));
    text.parse().unwrap_or_else(|_| panic!("{expression} gives {text}"))
}

#[test]
fn i4_foreign_frame_performance_now_is_coarse() {
    let mut h = i4_frame();
    let t = i4_frame_num(&mut h, "performance.now()");
    assert!(i4_coarse(t), "performance.now() in the frame of b.test gives {t}");
}

#[test]
fn i4_foreign_frame_event_time_stamp_is_coarse() {
    let mut h = i4_frame();
    let t = i4_frame_num(&mut h, "new Event('x').timeStamp");
    assert!(i4_coarse(t), "event.timeStamp in the frame of b.test gives {t}");
}

#[test]
fn i4_foreign_frame_date_now_has_milliseconds_only() {
    let mut h = i4_frame();
    let t = i4_frame_num(&mut h, "Date.now()");
    assert_eq!(t.fract(), 0.0);
}

#[test]
fn i4_frames_share_one_time_line() {
    // The time origin of each document is its own; the page and the frame read the same clock. The test records
    // the facts that the other tests of this file depend on.
    let mut h = i4_frame();
    let top = i4_num(&mut h, "performance.now()");
    let frame = i4_frame_num(&mut h, "performance.now()");
    assert!(top > 1000.0 && frame > 1000.0, "the page {top}, the frame {frame}");
}

// ---- A dedicated worker ----

const I4_WORKER: &str = "onmessage = () => postMessage([performance.now(), new Event('x').timeStamp, performance.timeOrigin,
    Date.now(), Temporal.Now.instant().epochNanoseconds.toString()]);";

/// The clocks of a worker as text: `performance.now()`, `event.timeStamp`, `performance.timeOrigin`,
/// `Date.now()`, and `Temporal.Now.instant().epochNanoseconds`.
fn i4_worker() -> Vec<String> {
    let mut h = empty();
    let wall = h.clock.clone();
    h.page.set_engine_setup(Box::new(move |engine| engine.set_clock(Box::new(I4Wall(wall.clone())))));
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(I4_BLANK));
    h.net.respond("GET", &format!("{ORIGIN}/w.js"), ScriptedResponse::new(200, "text/javascript", I4_WORKER.as_bytes()));
    h.page.navigate(&format!("{ORIGIN}/"));
    h.settle();
    i4_eval(&mut h, "window.answer = null; window.w = new Worker('/w.js'); w.onmessage = (e) => { answer = e.data; }; 0");
    i4_run(&mut h);
    h.clock.advance(I4_FINE);
    i4_eval(&mut h, "w.postMessage(0); 0");
    for _ in 0..20 {
        i4_run(&mut h);
        if i4_eval(&mut h, "String(answer !== null)") == "true" {
            break;
        }
    }
    let text = i4_eval(&mut h, "JSON.stringify(answer.map(String))");
    text.trim_matches(|c| c == '[' || c == ']').split(',').map(|s| s.trim_matches('"').to_string()).collect()
}

#[test]
fn i4_worker_performance_now_is_coarse() {
    let clocks = i4_worker();
    let t: f64 = clocks[0].parse().unwrap();
    assert!(i4_coarse(t), "performance.now() in a worker gives {t}");
}

#[test]
fn i4_worker_event_time_stamp_is_coarse() {
    let clocks = i4_worker();
    let t: f64 = clocks[1].parse().unwrap();
    assert!(i4_coarse(t), "event.timeStamp in a worker gives {t}");
}

#[test]
fn i4_worker_time_origin_is_coarse() {
    let clocks = i4_worker();
    let t: f64 = clocks[2].parse().unwrap();
    assert!(i4_coarse(t), "performance.timeOrigin in a worker gives {t}");
}

#[test]
fn i4_worker_date_now_has_milliseconds_only() {
    let clocks = i4_worker();
    let t: f64 = clocks[3].parse().unwrap();
    assert_eq!(t.fract(), 0.0, "Date.now() in a worker gives {t}");
}

#[test]
fn i4_worker_temporal_now_is_coarse() {
    let clocks = i4_worker();
    let ns: i128 = clocks[4].parse().unwrap();
    assert_eq!(ns % 100_000, 0, "Temporal.Now.instant() in a worker gives {ns} ns");
}
