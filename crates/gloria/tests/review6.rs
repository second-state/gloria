//! Review 6: the attack tests of an independent review of the changes after review 5.
//!
//! - Item 1: `frames::frame_sandbox` and each path that installs a document in a frame (the tests `r1_*`).
//! - Item 2: the paths from a sandboxed frame to the host (the tests `r2_*`).
//! - Item 3: the `keepalive` requests that outlive their document (the tests `r3_*`).
//! - Item 4: the text of a message that moves a port to another heap (`packData`; the tests `r4_*`).
//! - Items 5 and 6: the precision of the times that a script reads (the tests `r5_*` and `r6_*`).
//!
//! A test that shows a defect has `#[ignore = "defect: ..."]`. The other tests are regression tests.
//! The pages are at `http://a.test`, and the other origin is `http://b.test`.

mod common;

use common::{empty, Harness};
use gloria::host::{Clock, FixedText, ManualClock, Network, NetworkEvent, Request, RequestId, ScriptedNetwork, ScriptedResponse, TestEntropy};
use gloria::navigate::PageEvent;
use gloria::page::{Hosts, Page, Viewport};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

// ==== The helpers ====

/// `attempt(f)` gives the result of a function as text, or the name of the error that it throws.
const TOOLS: &str = "<script>function attempt(f) { try { return String(f()); } catch (e) { return 'throws ' + e.name; } }</script>";

/// The document that a frame loads. It records its origin and whether it reads the page.
const WHERE: &str = "<script>var where = [origin, attempt(() => parent.secret)];</script>";

fn html(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&format!("<!doctype html><title>doc</title><body>{TOOLS}{body}</body>"))
}

fn text(status: u16) -> ScriptedResponse {
    ScriptedResponse::new(status, "text/plain", b"")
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

fn file(path: &str, response: ScriptedResponse) -> (String, ScriptedResponse) {
    let url = if path.starts_with("http") { path.to_string() } else { format!("{A}{path}") };
    (url, response)
}

/// Gives the network of a harness the files of a test, and loads `http://a.test/` with a secret.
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

fn requested(h: &Harness, method: &str, url: &str) -> bool {
    h.net.requests().iter().any(|r| r.method == method && r.url == url)
}

fn open_requests(events: &[PageEvent]) -> Vec<String> {
    events.iter().filter_map(|e| if let PageEvent::OpenUrlRequest { url } = e { Some(url.clone()) } else { None }).collect()
}

/// A network that records the requests that the page starts and cancels.
struct CancelNet {
    inner: ScriptedNetwork,
    started: Rc<RefCell<Vec<(RequestId, String, String)>>>,
    canceled: Rc<RefCell<Vec<RequestId>>>,
}

impl Network for CancelNet {
    fn start(&mut self, id: RequestId, request: Request) {
        self.started.borrow_mut().push((id, request.method.clone(), request.url.clone()));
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

type Started = Rc<RefCell<Vec<(RequestId, String, String)>>>;
type Canceled = Rc<RefCell<Vec<RequestId>>>;

fn cancel_harness() -> (Harness, Started, Canceled) {
    let net = ScriptedNetwork::new();
    let clock = ManualClock::new();
    let (started, canceled) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let network = CancelNet { inner: net.clone(), started: started.clone(), canceled: canceled.clone() };
    let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(network), clock: Box::new(clock.clone()), entropy: Box::new(TestEntropy::new()) };
    let page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    (Harness { page, net, clock }, started, canceled)
}

// ==== Item 1: frame_sandbox for each new document of a frame ====

/// The frame goes from `/one` to `/two`. The page then adds `sandbox`, and the frame goes back in its history.
/// A traversal installs a new document: it gets the flags of the attribute now.
#[test]
fn r1_history_back_into_a_frame_after_the_sandbox_was_added() {
    let mut h = page("<iframe id=f src='/one'></iframe>", &[file("/one", html(WHERE)), file("/two", html(WHERE))]);
    eval_frame(&mut h, 0, "location.href = '/two'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return where"), r#"["http://a.test","the secret of a"]"#);
    eval(&mut h, "document.getElementById('f').setAttribute('sandbox', 'allow-scripts'); return 1");
    eval_frame(&mut h, 0, "history.back(); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [location.pathname, where]"), r#"["/one",["null","throws SecurityError"]]"#);
}

/// Without `allow-same-origin` the document cannot reach its `iframe` element: it cannot remove the attribute,
/// and a reload keeps the sandbox.
#[test]
fn r1_a_sandbox_without_allow_same_origin_cannot_remove_its_attribute() {
    let inner = "<script>var tries = [String(frameElement), attempt(() => parent.document.getElementById('f').removeAttribute('sandbox')),
        attempt(() => top.document.querySelector('iframe').sandbox = 'allow-scripts allow-same-origin')];</script>";
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>", &[file("/boxed", html(&format!("{inner}{WHERE}")))]);
    assert_eq!(eval_frame(&mut h, 0, "return tries"), r#"["null","throws SecurityError","throws SecurityError"]"#);
    eval_frame(&mut h, 0, "location.reload(); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return where"), r#"["null","throws SecurityError"]"#);
    assert_eq!(eval(&mut h, "return document.getElementById('f').getAttribute('sandbox')"), r#""allow-scripts""#);
}

/// `allow-scripts allow-same-origin`: the document can remove the attribute and reload without the sandbox. The
/// HTML Standard permits this escape (it warns authors about the two tokens together).
#[test]
fn r1_allow_scripts_with_allow_same_origin_can_remove_the_attribute() {
    let mut h = page("<iframe id=f sandbox='allow-scripts allow-same-origin' src='/boxed'></iframe>", &[file("/boxed", html(WHERE))]);
    eval_frame(&mut h, 0, "frameElement.removeAttribute('sandbox'); location.reload(); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return where"), r#"["http://a.test","the secret of a"]"#);
}

/// A frame in a sandboxed frame. The page removes the attribute of the outer frame, and the inner frame reloads.
/// The outer document keeps its flags until it is replaced, so the inner document keeps the sandbox.
#[test]
fn r1_a_frame_in_a_sandboxed_frame_keeps_the_flags_of_the_outer_document() {
    let mut h = page(
        "<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>",
        &[file("/boxed", html("<iframe id=g src='/inner'></iframe>")), file("/inner", html("<script>var me = [origin, attempt(() => top.secret)];</script>"))],
    );
    assert_eq!(eval_frame(&mut h, 1, "return me"), r#"["null","throws SecurityError"]"#);
    eval(&mut h, "document.getElementById('f').removeAttribute('sandbox'); return 1");
    eval_frame(&mut h, 1, "location.reload(); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 1, "return me"), r#"["null","throws SecurityError"]"#);
}

/// The first document of a frame (`about:blank`) gets the flags of the attribute that the element has when the
/// page makes the document.
#[test]
fn r1_the_first_document_gets_the_attribute_of_the_element() {
    let mut h = page("", &[]);
    let out = eval(&mut h, "const f = document.createElement('iframe'); f.sandbox = 'allow-scripts'; document.body.append(f); return [f.contentDocument, attempt(() => f.contentWindow.document)]");
    assert_eq!(out, r#"[null,"throws SecurityError"]"#);
}

/// A script appends an `iframe` without `src` and reads `contentWindow`: the page makes the first document then,
/// without a sandbox. In the same task the script sets `sandbox` and `src = 'about:blank'`. That is not the
/// initial insertion, so the HTML Standard ("process the iframe attributes") navigates the frame to a new
/// `about:blank` document with the flags of the attribute. `load_frame` sees no earlier key (`first`), and it
/// keeps the first document: the frame shows a document without the sandbox, which the page reads, while the
/// element has `sandbox`. A page that then writes content into the frame expects the sandbox.
#[test]
fn r1_about_blank_after_the_attribute_changed_gets_the_sandbox() {
    let mut h = page("", &[]);
    eval(&mut h, "const g = document.createElement('iframe'); g.id = 'g'; document.body.append(g); g.contentWindow; g.sandbox = 'allow-scripts'; g.src = 'about:blank'; return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "const g = document.getElementById('g'); return [g.contentDocument, attempt(() => g.contentWindow.origin)]"), r#"[null,"throws SecurityError"]"#);
}

/// The same steps without the change of `src`: the document of the insertion stays, with the content that the
/// script wrote, also after a change of `sandbox` (the attribute applies to the next document).
#[test]
fn r1_the_first_document_stays_while_src_does_not_change() {
    let mut h = page("", &[]);
    eval(&mut h, "const g = document.createElement('iframe'); g.id = 'g'; g.src = 'about:blank'; document.body.append(g); g.contentDocument.body.textContent = 'kept'; g.sandbox = 'allow-scripts'; return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.getElementById('g').contentDocument.body.textContent"), r#""kept""#);
}

/// A `javascript:` URL from the page into a frame with `allow-same-origin` and without `allow-scripts` does not
/// run.
#[test]
fn r1_a_javascript_url_does_not_run_in_a_frame_without_scripts() {
    let mut h = page("<iframe id=f sandbox='allow-same-origin' src='/boxed'></iframe>", &[file("/boxed", html("<p>box</p>"))]);
    eval(&mut h, "window.ran = 0; document.getElementById('f').contentWindow.location.href = 'javascript:parent.ran = 1'; return 1");
    settle(&mut h);
    eval(&mut h, "document.getElementById('f').src = 'javascript:parent.ran = 2'; return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return ran"), "0");
}

/// A form of the page whose `target` names a frame. The page adds an empty `sandbox` attribute first: the
/// scripts of the new document must not run.
#[test]
fn r1_a_form_target_into_a_frame_after_the_sandbox_was_added() {
    let mut h = page(
        "<iframe id=f name=kid src='/inner'></iframe><form id=fm action='/next' method=post target=kid></form>",
        &[file("/inner", html("")), file("/next", html("<script>fetch('/ran');</script>")), file("/ran", text(200))],
    );
    eval(&mut h, "document.getElementById('f').setAttribute('sandbox', ''); document.getElementById('fm').submit(); return 1");
    settle(&mut h);
    assert!(requested(&h, "POST", &format!("{A}/next")), "the frame did not navigate");
    assert!(!requested(&h, "GET", &format!("{A}/ran")), "a script ran in a frame whose element has an empty sandbox attribute");
}

// ==== Item 2: the paths from a sandboxed frame to the host ====

/// A sandboxed frame navigates itself to a scheme that the page does not load (`tel:`, `intent:`, a scheme of
/// an application). `navigate_with` gives each such URL to the host (`PageEvent::OpenUrlRequest`) without a check
/// of the sandbox: the host opens another program for a frame without `allow-popups` and without
/// `allow-top-navigation`. The HTML Standard sets the "sandboxed custom protocols navigation browsing context flag"
/// for each `sandbox` attribute without `allow-popups`, `allow-top-navigation`, or
/// `allow-top-navigation-to-custom-protocols`; with the flag, the navigation does not go to external software.
#[test]
fn r2_a_sandboxed_script_does_not_give_the_host_a_custom_scheme() {
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>", &[file("/boxed", html(""))]);
    h.page.take_events();
    eval_frame(&mut h, 0, "location.href = 'tel:5550100'; return 1");
    settle(&mut h);
    let urls = open_requests(&h.page.take_events());
    assert!(urls.is_empty(), "the host got {urls:?} from a frame with sandbox='allow-scripts'");
}

/// The same defect without a script and without an action of the user: `meta http-equiv=refresh` in a frame
/// with an empty `sandbox` attribute.
#[test]
fn r2_a_sandbox_without_scripts_does_not_give_the_host_a_custom_scheme() {
    let h = empty();
    h.net.respond("GET", &format!("{A}/boxed"), ScriptedResponse::html("<meta http-equiv=refresh content='0;url=tel:5550100'><p>box</p>"));
    let mut h = load(h, "<iframe sandbox='' src='/boxed'></iframe>", &[]);
    settle(&mut h);
    let urls = open_requests(&h.page.take_events());
    assert!(urls.is_empty(), "the host got {urls:?} from a frame with an empty sandbox attribute");
}

/// The tokens that clear the flag: `allow-top-navigation-to-custom-protocols`, `allow-popups`, and
/// `allow-top-navigation`. `allow-top-navigation-by-user-activation` needs an action of the user. The page itself
/// and a page that navigates its sandboxed frame (the document that asks has no sandbox) give the URL. A refused
/// URL is a `FrameBlocked` event.
#[test]
fn r2_the_tokens_that_permit_a_custom_scheme() {
    let frames = ["allow-scripts allow-top-navigation-to-custom-protocols", "allow-scripts allow-popups", "allow-scripts allow-top-navigation", "allow-scripts allow-top-navigation-by-user-activation"];
    let body: String = frames.iter().map(|f| format!("<iframe sandbox='{f}' src='/boxed'></iframe>")).collect();
    let mut h = page(&format!("{body}<iframe id=s sandbox='allow-scripts' src='/boxed'></iframe>"), &[file("/boxed", html(""))]);
    h.page.take_events();
    for i in 0..frames.len() {
        eval_frame(&mut h, i, &format!("location.href = 'tel:{i}'; return 1"));
        settle(&mut h);
    }
    let events = h.page.take_events();
    assert_eq!(open_requests(&events), ["tel:0", "tel:1", "tel:2"]);
    let blocked: Vec<&str> = events.iter().filter_map(|e| if let PageEvent::FrameBlocked { url, .. } = e { Some(url.as_str()) } else { None }).collect();
    assert_eq!(blocked, ["tel:3"]);
    eval(&mut h, "document.getElementById('s').contentWindow.location.href = 'tel:4'; location.href = 'tel:5'; return 1");
    settle(&mut h);
    assert_eq!(open_requests(&h.page.take_events()), ["tel:4", "tel:5"]);
}

/// A frame without a sandbox calls `open` of the window of a sandboxed frame of the same origin: the flags of the
/// caller (the entry document) apply, so the host gets the URL.
#[test]
fn r2_open_of_a_sandboxed_frame_called_by_the_page() {
    let mut h = page("<iframe id=f sandbox='allow-scripts allow-same-origin' src='/boxed'></iframe>", &[file("/boxed", html(""))]);
    h.page.take_events();
    eval(&mut h, "document.getElementById('f').contentWindow.open('http://a.test/ugc'); return 1");
    settle(&mut h);
    assert_eq!(open_requests(&h.page.take_events()), ["http://a.test/ugc"]);
    eval_frame(&mut h, 0, "open('http://a.test/ugc2'); return 1");
    settle(&mut h);
    assert!(open_requests(&h.page.take_events()).is_empty());
}

/// `meta http-equiv=refresh` in a frame whose sandbox has no `allow-scripts`. The HTML Standard ("shared
/// declarative refresh steps") does nothing when the "sandboxed automatic features browsing context flag" is set.
/// The page navigates the frame. The frame keeps the sandbox, so this is a difference from the standard only.
#[test]
fn r2_meta_refresh_does_not_run_in_a_sandbox_without_scripts() {
    let h = empty();
    h.net.respond("GET", &format!("{A}/boxed"), ScriptedResponse::html("<meta http-equiv=refresh content='0;url=/next'><p>box</p>"));
    let mut h = load(h, "<iframe sandbox='' src='/boxed'></iframe>", &[file("/next", html(""))]);
    settle(&mut h);
    assert!(!requested(&h, "GET", &format!("{A}/next")));
}

/// A link and a form with `target=_blank` in a sandboxed frame without `allow-popups`: the host gets nothing.
#[test]
fn r2_target_blank_in_a_sandbox_does_not_reach_the_host() {
    let link = "<a id=l href='http://a.test/ugc' target=_blank>l</a>";
    let form = "<form id=fm action='http://a.test/ugc' target=_blank></form>";
    let mut h = page(
        "<iframe sandbox='allow-scripts' src='/link'></iframe><iframe sandbox='allow-scripts allow-forms' src='/form'></iframe>",
        &[file("/link", html(link)), file("/form", html(form)), file("/ugc", html(""))],
    );
    h.page.take_events();
    eval_frame(&mut h, 0, "document.getElementById('l').click(); return 1");
    eval_frame(&mut h, 1, "document.getElementById('fm').submit(); return 1");
    settle(&mut h);
    let urls = open_requests(&h.page.take_events());
    assert!(urls.is_empty(), "{urls:?}");
    assert_eq!(eval(&mut h, "return document.title"), r#""doc""#);
}

/// A frame in a sandboxed frame with `allow-popups` and without `allow-popups-to-escape-sandbox`: its flags
/// include the flags of the outer document, and `open()` and `noopener` give the host nothing.
#[test]
fn r2_open_from_a_frame_in_a_sandboxed_frame() {
    let mut h = page(
        "<iframe sandbox='allow-scripts allow-popups' src='/boxed'></iframe>",
        &[file("/boxed", html("<iframe src='/kid'></iframe>")), file("/kid", html(""))],
    );
    h.page.take_events();
    eval_frame(&mut h, 1, "open('http://a.test/ugc'); open('http://a.test/ugc', '_blank', 'noopener'); return 1");
    settle(&mut h);
    eval_frame(&mut h, 0, "open('http://a.test/ugc', '', 'noopener,noreferrer'); return 1");
    settle(&mut h);
    let urls = open_requests(&h.page.take_events());
    assert!(urls.is_empty(), "{urls:?}");
}

/// A sandboxed frame with `allow-same-origin` calls `open` of the window of the page. The HTML Standard uses the
/// document of the entry global object (the frame) as the source: its sandbox applies. The page uses the state of
/// the realm of the function (`$.state('open')` of the page reads the `Core` of the page), so the host gets the URL.
/// The same frame can remove its attribute and reload (`allow-scripts allow-same-origin`), so this gives it
/// nothing new; the severity is low.
#[test]
fn r2_open_of_the_page_called_by_a_sandboxed_frame() {
    let mut h = page("<iframe sandbox='allow-scripts allow-same-origin allow-popups' src='/boxed'></iframe>", &[file("/boxed", html(""))]);
    h.page.take_events();
    eval_frame(&mut h, 0, "parent.open('http://a.test/ugc'); parent.open.call(parent, 'http://a.test/ugc2'); return 1");
    settle(&mut h);
    let urls = open_requests(&h.page.take_events());
    assert!(urls.is_empty(), "the host got {urls:?}");
}

// ==== Item 3: the keepalive requests ====

/// The document of a frame sends a `keepalive` fetch in `pagehide`, and the frame then shows a document of
/// another origin. The response comes later with a cookie. The page drops the response: the new document gets no
/// event, and the cookie is not stored.
#[test]
fn r3_the_response_of_a_kept_request_goes_nowhere() {
    let inner = "<script>addEventListener('pagehide', () => { fetch('/keep', { method: 'POST', body: 'bye', keepalive: true }); });</script>";
    let mut h = page(
        "<iframe id=f src='/inner'></iframe>",
        &[file("/inner", html(inner)), file(&format!("{B}/frame"), html("<script>var heard = []; addEventListener('error', () => heard.push('error'));</script>")), file("/keep", text(200).header("Set-Cookie", "kept=1; Path=/"))],
    );
    h.net.hold("POST", &format!("{A}/keep"));
    eval(&mut h, "document.getElementById('f').src = 'http://b.test/frame'; return 1");
    settle(&mut h);
    assert!(requested(&h, "POST", &format!("{A}/keep")));
    h.net.release("POST", &format!("{A}/keep"));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.cookie"), r#""""#);
    assert_eq!(eval_frame(&mut h, 0, "return [origin, heard]"), r#"["http://b.test",[]]"#);
}

/// The limit of 64 KiB counts the bytes of the body that the page sends, for a Blob, a FormData, a
/// URLSearchParams, and a stream.
#[test]
fn r3_the_keepalive_limit_counts_each_kind_of_body() {
    let mut h = page("", &[file("/k", text(200))]);
    h.net.hold("POST", &format!("{A}/k"));
    let code = "window.got = [];
        const big = 'x'.repeat(40 * 1024);
        const send = (name, body, extra) => fetch('/k', Object.assign({ method: 'POST', body, keepalive: true }, extra)).then(() => got.push(name + ' sent'), (e) => got.push(name + ' ' + e.name));
        send('blob', new Blob([big]));
        const fd = new FormData(); fd.append('a', big); send('form', fd);
        send('params', new URLSearchParams({ a: big }));
        const stream = new ReadableStream({ start(c) { c.enqueue(new TextEncoder().encode(big)); c.close(); } });
        try { send('stream', stream, { duplex: 'half' }); } catch (e) { got.push('stream throws ' + e.name); }
        return 1";
    eval(&mut h, code);
    settle(&mut h);
    let got = eval(&mut h, "return got.sort()");
    assert!(got.contains("form TypeError") && got.contains("params TypeError") && got.contains("stream"), "{got}");
    assert!(!got.contains("stream sent"), "{got}");
    let posts = h.net.requests().iter().filter(|r| r.method == "POST" && r.url.ends_with("/k")).count();
    assert_eq!(posts, 1, "{got}");
}

/// A beacon to another origin with a type that needs a CORS preflight, sent in `pagehide`. The preflight is
/// open when the document goes away. The page keeps the preflight (`Core::end_fetch`), but the POST needs the
/// script of the document that went away (`fetching` in `net.js` sends it after the preflight response). The
/// POST never goes, and `sendBeacon` gave `true`. The Fetch Standard runs the whole fetch without the document.
#[test]
fn r3_a_kept_beacon_with_a_preflight_sends_its_post() {
    let inner = "<script>addEventListener('pagehide', () => { navigator.sendBeacon('http://b.test/b', new Blob(['{}'], { type: 'application/json' })); });</script>";
    let mut h = page("<iframe id=f src='/inner'></iframe>", &[file("/inner", html(inner)), file("/next", html(""))]);
    h.net.respond("OPTIONS", &format!("{B}/b"), text(200).header("Access-Control-Allow-Origin", A).header("Access-Control-Allow-Headers", "content-type").header("Access-Control-Allow-Credentials", "true"));
    h.net.respond("POST", &format!("{B}/b"), text(204));
    h.net.hold("OPTIONS", &format!("{B}/b"));
    eval(&mut h, "document.getElementById('f').src = '/next'; return 1");
    settle(&mut h);
    assert!(requested(&h, "OPTIONS", &format!("{B}/b")), "the document sent no preflight");
    h.net.release("OPTIONS", &format!("{B}/b"));
    settle(&mut h);
    assert!(requested(&h, "POST", &format!("{B}/b")), "the beacon was lost");
}

/// A `keepalive` fetch whose response is a redirect, and whose document went away before the response. The page
/// follows redirects in the script of the document (`net.js`), so the request does not reach the new URL.
#[test]
fn r3_a_kept_request_follows_a_redirect() {
    let inner = "<script>addEventListener('pagehide', () => { fetch('/r', { method: 'POST', body: 'bye', keepalive: true }); });</script>";
    let mut h = page("<iframe id=f src='/inner'></iframe>", &[file("/inner", html(inner)), file("/next", html("")), file("/final", text(204))]);
    h.net.respond("POST", &format!("{A}/r"), ScriptedResponse::redirect(307, "/final"));
    h.net.hold("POST", &format!("{A}/r"));
    eval(&mut h, "document.getElementById('f').src = '/next'; return 1");
    settle(&mut h);
    h.net.release("POST", &format!("{A}/r"));
    settle(&mut h);
    assert!(requested(&h, "POST", &format!("{A}/final")), "the redirect of the kept request was not followed");
}

/// The list of kept requests belongs to the page, and nothing ends a request that the server holds. A document of
/// one site fills the list with 32 requests of one byte, and the user goes to another site. The beacon of the
/// second site in `pagehide` is canceled. The limit protects the host, but one site takes the place of the
/// requests of the next sites of the page.
#[test]
fn r3_a_site_does_not_take_the_kept_requests_of_the_next_site() {
    let (h, started, canceled) = cancel_harness();
    let fill = "<script>for (let i = 0; i < 40; i++) fetch('/hang?' + i, { method: 'POST', body: 'x', keepalive: true });</script>";
    for i in 0..40 {
        h.net.respond("POST", &format!("{A}/hang?{i}"), text(204));
        h.net.hold("POST", &format!("{A}/hang?{i}"));
    }
    let mut h = load(h, fill, &[]);
    h.net.respond("GET", &format!("{B}/"), html("<script>addEventListener('pagehide', () => navigator.sendBeacon('/beacon', 'bye'));</script>"));
    h.net.respond("POST", &format!("{B}/beacon"), text(204));
    h.net.hold("POST", &format!("{B}/beacon"));
    h.net.respond("GET", &format!("{B}/next"), html(""));
    h.page.navigate(&format!("{B}/"));
    settle(&mut h);
    h.page.navigate(&format!("{B}/next"));
    settle(&mut h);
    let beacon: Vec<RequestId> = started.borrow().iter().filter(|(_, m, u)| m == "POST" && u == &format!("{B}/beacon")).map(|(id, _, _)| *id).collect();
    assert_eq!(beacon.len(), 1);
    assert!(!canceled.borrow().contains(&beacon[0]), "the page canceled the beacon of b.test");
}

/// The kept requests of a site that the server holds end after 30 seconds of the Clock, and their places go to
/// the next site.
#[test]
fn r3_a_kept_request_ends_after_30_seconds() {
    let (h, started, canceled) = cancel_harness();
    let fill = "<script>for (let i = 0; i < 40; i++) fetch('/hang?' + i, { method: 'POST', body: 'x', keepalive: true });</script>";
    for i in 0..40 {
        h.net.respond("POST", &format!("{A}/hang?{i}"), text(204));
        h.net.hold("POST", &format!("{A}/hang?{i}"));
    }
    let mut h = load(h, fill, &[]);
    h.net.respond("GET", &format!("{B}/"), html(""));
    h.page.navigate(&format!("{B}/"));
    settle(&mut h);
    let hang: Vec<RequestId> = started.borrow().iter().filter(|(_, m, u)| m == "POST" && u.contains("/hang?")).map(|(id, _, _)| *id).collect();
    let kept = hang.iter().filter(|id| !canceled.borrow().contains(id)).count();
    assert_eq!(kept, 16, "one origin holds one half of the places");
    h.clock.advance(30_000.0);
    settle(&mut h);
    assert!(hang.iter().all(|id| canceled.borrow().contains(id)), "a kept request stays after 30 seconds");
}

/// A kept request with a header that is not safelisted goes to another origin through a redirect. The page sends
/// the preflight to the new origin, and the request only if the preflight permits it.
#[test]
fn r3_a_kept_redirect_to_another_origin_has_a_preflight() {
    let inner = "<script>addEventListener('pagehide', () => {
        fetch('/r1', { method: 'POST', body: 'a', keepalive: true, headers: { 'x-a': '1' } });
        fetch('/r2', { method: 'POST', body: 'b', keepalive: true, headers: { 'x-a': '1' } });
      });</script>";
    let mut h = page("<iframe id=f src='/inner'></iframe>", &[file("/inner", html(inner)), file("/next", html(""))]);
    for (from, to) in [("/r1", "/no"), ("/r2", "/yes")] {
        h.net.respond("POST", &format!("{A}{from}"), ScriptedResponse::redirect(307, &format!("{B}{to}")));
        h.net.hold("POST", &format!("{A}{from}"));
    }
    h.net.respond("OPTIONS", &format!("{B}/no"), text(200).header("Access-Control-Allow-Origin", A));
    h.net.respond("OPTIONS", &format!("{B}/yes"), text(200).header("Access-Control-Allow-Origin", A).header("Access-Control-Allow-Headers", "x-a"));
    h.net.respond("POST", &format!("{B}/no"), text(204));
    h.net.respond("POST", &format!("{B}/yes"), text(204));
    eval(&mut h, "document.getElementById('f').src = '/next'; return 1");
    settle(&mut h);
    h.net.release("POST", &format!("{A}/r1"));
    h.net.release("POST", &format!("{A}/r2"));
    settle(&mut h);
    assert!(requested(&h, "OPTIONS", &format!("{B}/no")) && requested(&h, "OPTIONS", &format!("{B}/yes")));
    assert!(!requested(&h, "POST", &format!("{B}/no")), "the request went after a preflight that does not permit it");
    let post = h.net.requests().into_iter().find(|r| r.method == "POST" && r.url == format!("{B}/yes")).expect("the permitted request went");
    let origin = post.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("origin")).map(|(_, v)| v.as_str());
    assert_eq!(origin, Some(A));
    assert_eq!(post.body, b"b");
}

// ==== Item 4: the text of a message that moves a port ====

/// The page of item 4. `/echo.js` sends back the text of each message and the number of its ports.
fn port_page() -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), html("<script>var heard = [];</script>"));
    h.net.respond("GET", &format!("{A}/echo.js"), ScriptedResponse::new(200, "text/javascript", b"onmessage = (e) => postMessage(JSON.stringify(e.data) + ' ' + e.ports.length);"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

/// A script changes `toJSON` of `Object.prototype`, of `Array.prototype`, and of `String.prototype`, so that
/// each call gives a longer text. The bindings make the text of the message two times (`packData`); the two texts
/// must be the same, and the functions of the script must not run.
#[test]
fn r4_tojson_of_the_script_does_not_change_the_text_of_the_message() {
    let mut h = port_page();
    h.net.respond("GET", &format!("{A}/parts.js"), ScriptedResponse::new(200, "text/javascript", b"onmessage = (e) => postMessage([e.data.a[0], e.data.a[1], String(e.data.a[2]), e.data.d.getTime(), e.ports.length].join('|'));"));
    let code = "window.calls = 0;
        for (const p of [Object.prototype, Array.prototype, String.prototype, Number.prototype, BigInt.prototype]) {
          Object.defineProperty(p, 'toJSON', { configurable: true, value() { calls++; return 'x'.repeat(calls * 1000); } });
        }
        window.w = new Worker('/parts.js'); w.onmessage = (e) => heard.push(e.data);
        const c = new MessageChannel(); c.port1.postMessage({ q: 1 });
        w.postMessage({ a: [1, 'b', 2n], d: new Date(0) }, [c.port2]);
        String(calls)";
    assert_eq!(h.page.eval(code).unwrap(), "0");
    settle(&mut h);
    // The page reads the result without `JSON.stringify`: the functions of the script would run for it.
    assert_eq!(h.page.eval("calls + ' ' + heard.join()").unwrap(), "0 1|b|2|0|1");
}

/// A port has a message that it did not dispatch, and the JSON text of that message is longer than the longest
/// string. The page moves the port to a worker. The dry run of `packData` covers only the text of the outer
/// message: `S.ports.out` takes the port from its object and empties its queue, and then `packData` of the queued
/// message throws a RangeError. The `postMessage` call fails, and the port and its message are lost. The comment
/// of `serialize` says that an error before the transfer leaves each object with its owner.
#[test]
fn r4_a_queued_message_that_is_too_long_does_not_lose_the_port() {
    let mut h = port_page();
    h.page.set_heap_limit(64 * 1024 * 1024);
    let code = "window.w = new Worker('/echo.js'); window.c = new MessageChannel();
        c.port1.postMessage('a'.repeat(4 * 1024 * 1024));
        return attempt(() => w.postMessage(0, [c.port2]))";
    let out = eval(&mut h, code);
    settle(&mut h);
    assert_eq!(h.page.message_memory(), 0);
    assert_eq!(h.page.worker_stats().port_ends, 0);
    eval(&mut h, "c.port2.onmessage = (e) => heard.push(e.data.length); return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return heard"), "[4194304]", "postMessage gave {out}, and the port lost its message");
}

/// Many ports with queued messages over the budget, in one task. Each `portLeave` checks the budget, so the
/// messages that wait stay at or below the limit, also before the next `pump`.
#[test]
fn r4_ports_with_queued_messages_stay_in_the_budget() {
    let mut h = port_page();
    h.page.set_message_limit(1000 * 1024);
    h.net.respond("GET", &format!("{A}/never.js"), ScriptedResponse::new(200, "text/javascript", b""));
    h.net.hold("GET", &format!("{A}/never.js"));
    let code = "window.w = new Worker('/never.js'); const out = [];
        for (let i = 0; i < 8; i++) { const c = new MessageChannel(); c.port1.postMessage(new ArrayBuffer(300 * 1024)); out.push(attempt(() => w.postMessage(0, [c.port2]))); }
        return out";
    let out = eval(&mut h, code);
    let held = h.page.message_memory();
    assert!(held <= 1000 * 1024, "{held} bytes wait; {out}");
    assert!(out.contains("QuotaExceededError"), "{out}");
}

// ==== Items 5 and 6: the precision of time ====

/// The wall clock of the engine: 2026-01-01T00:00:00Z plus the time of the manual clock, in nanoseconds.
struct Wall(ManualClock);

impl gloria_js::clock::Clock for Wall {
    fn now(&self) -> i128 {
        1_767_225_600_000_000_000 + (self.0.now() * 1_000_000.0).round() as i128
    }
    fn time_zone(&self) -> String {
        "UTC".into()
    }
}

/// A page whose document starts at a time with a fraction of 0.05 ms, with the wall clock on the manual clock.
fn time_page(body: &str) -> Harness {
    let mut h = empty();
    let wall = h.clock.clone();
    h.page.set_engine_setup(Box::new(move |engine| engine.set_clock(Box::new(Wall(wall.clone())))));
    h.net.respond("GET", &format!("{A}/"), html(body));
    h.clock.advance(1000.05);
    h.page.navigate(&format!("{A}/"));
    h.settle();
    h
}

/// `performance.now()` is the time since the time origin, floored to 0.1 ms (`Core::now`). The time origin has
/// the full precision of the host. `Temporal.Now` and `Date` floor the time of the wall clock. Thus a document has
/// two grids of 0.1 ms with an offset: the fraction of the time origin. One read of the two clocks tells in which
/// half of a step of 0.1 ms the clock is. A page with N documents (frames, workers) has N grids, and a script
/// reads the clock with a precision of about 0.1 / N ms. High Resolution Time coarsens the moment and then takes
/// the duration from the time origin, so each clock of the page has one grid. A fix: floor the time origin to
/// 0.1 ms too.
#[test]
fn r5_performance_now_and_temporal_now_have_one_grid() {
    let mut h = time_page("");
    let mut offsets = Vec::new();
    for _ in 0..20 {
        h.clock.advance(0.01);
        let pair = eval(&mut h, "return [Temporal.Now.instant().epochNanoseconds.toString(), performance.now()]");
        let parts: Vec<&str> = pair.trim_matches(|c| c == '[' || c == ']').split(',').collect();
        let wall: i128 = parts[0].trim_matches('"').parse().unwrap();
        let now: f64 = parts[1].parse().unwrap();
        offsets.push(wall - (now * 1e6).round() as i128);
    }
    offsets.dedup();
    assert_eq!(offsets.len(), 1, "the offset between the two clocks changes inside a step of 0.1 ms: {offsets:?}");
}

/// The same defect with two documents: the page and a frame that a script made at another fraction of 0.1 ms.
#[test]
fn r5_two_documents_have_one_grid() {
    let mut h = time_page("");
    h.clock.advance(0.03);
    eval(&mut h, "window.f = document.createElement('iframe'); document.body.append(f); f.contentWindow; return 1");
    let mut offsets = Vec::new();
    for _ in 0..20 {
        h.clock.advance(0.01);
        let d: f64 = eval(&mut h, "return Math.round((performance.now() - f.contentWindow.performance.now()) * 1000)").parse().unwrap();
        offsets.push(d as i64);
    }
    offsets.dedup();
    assert_eq!(offsets.len(), 1, "the difference of the two clocks changes: {offsets:?} microseconds");
}

/// A host that calls `set_engine_setup` two times, with a setup that sets a fine clock each time: the engine
/// clock stays coarse. The frames of the page use the same engine.
#[test]
fn r5_a_second_engine_setup_keeps_the_clock_coarse() {
    let mut h = empty();
    for _ in 0..2 {
        let wall = h.clock.clone();
        h.page.set_engine_setup(Box::new(move |engine| engine.set_clock(Box::new(Wall(wall.clone())))));
    }
    h.net.respond("GET", &format!("{A}/"), html("<iframe srcdoc='<p>x</p>'></iframe>"));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h.clock.advance(1_000.123_456);
    let top: i128 = eval(&mut h, "return Temporal.Now.instant().epochNanoseconds.toString()").trim_matches('"').parse().unwrap();
    let frame: i128 = eval_frame(&mut h, 0, "return Temporal.Now.instant().epochNanoseconds.toString()").trim_matches('"').parse().unwrap();
    assert_eq!((top % 100_000, frame % 100_000), (0, 0), "{top} {frame}");
}

/// The time of a `fetch` as a script sees it, in a worker and in the page: a multiple of 0.1 ms. (A script can
/// measure how long a request takes; the standard does not ask to hide that. The test records the precision.)
#[test]
fn r5_the_duration_of_a_fetch_is_coarse() {
    let mut h = time_page("");
    h.net.respond("GET", &format!("{A}/x"), text(200));
    h.net.hold("GET", &format!("{A}/x"));
    eval(&mut h, "window.took = -1; const t = performance.now(); fetch('/x').then(() => { took = performance.now() - t; }); return 1");
    h.clock.advance(0.123_45);
    h.net.release("GET", &format!("{A}/x"));
    h.settle();
    let took: f64 = eval(&mut h, "return took").parse().unwrap();
    assert!(took >= 0.0, "the fetch ended");
    assert!(((took * 10.0) - (took * 10.0).round()).abs() < 1e-6, "{took}");
}

/// A clock that moves forward by one microsecond at each read.
#[derive(Clone)]
struct TickClock(Rc<Cell<f64>>);

impl Clock for TickClock {
    fn now(&self) -> f64 {
        let t = self.0.get();
        self.0.set(t + 0.001);
        t
    }
}

/// Item 6, the clock-edge technique. The clock of a real host moves while a script runs. A script spins until
/// `performance.now()` changes and counts the turns: with edges at fixed places, the count gives the place of the
/// clock in its step of 0.1 ms, with the precision of one turn (one microsecond here). The page moves the edge of
/// each step by an amount from 0 to 0.1 ms (`script_time`; the design, "The precision of time").
///
/// The test of the review compared two counts and expected them to be equal. With moving edges two counts are
/// equal only by chance, so the test now starts 20 spins at the same place in a step (0.03 ms after the edge of
/// a plain grid, 1.7 ms apart). With fixed edges the 20 counts are the same. With moving edges they spread over
/// about 100 turns: the count does not tell the place of the clock better than a step of 0.1 ms.
#[test]
fn r6_a_spin_loop_does_not_find_the_place_in_a_step() {
    let net = ScriptedNetwork::new();
    let time = Rc::new(Cell::new(0.0));
    let hosts = Hosts { text: Box::new(FixedText::new()), network: Box::new(net.clone()), clock: Box::new(TickClock(time.clone())), entropy: Box::new(TestEntropy::new()) };
    let mut page = Page::new(hosts, Viewport { width: 400.0, height: 300.0, device_pixel_ratio: 1.0 });
    net.respond("GET", &format!("{A}/"), html(""));
    page.navigate(&format!("{A}/"));
    for _ in 0..8 {
        page.pump();
    }
    let spin = "(() => { const a = performance.now(); let n = 0; while (performance.now() === a) n++; return n; })()";
    let mut counts = Vec::new();
    for i in 0..20 {
        time.set(10_000.0 + i as f64 * 1.7 + 0.03);
        counts.push(page.eval(spin).unwrap().parse::<i64>().unwrap());
    }
    let spread = counts.iter().max().unwrap() - counts.iter().min().unwrap();
    assert!(spread >= 50, "the spin counts {counts:?} follow the place of the clock in its step");
    assert!(counts.iter().all(|n| *n <= 200), "{counts:?}");
}


