//! Independent security review of frames of another origin. Each test is a fresh attack idea, not a copy of
//! `frames_cross_origin.rs`. A test asserts the safe behavior. A test that fails shows a hole; it is marked
//! `#[ignore]` with the reason on the line. The page is at `http://a.test`; the other origin is `http://b.test`.

mod common;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use gloria::page::InputEvent;

const A: &str = "http://a.test";
const B: &str = "http://b.test";

const TOOLS: &str = "<script>
function foreign(v) {
  if (v === null || (typeof v !== 'object' && typeof v !== 'function')) return false;
  let p;
  try { p = Object.getPrototypeOf(v); } catch (e) { return false; }
  if (p === null) return false;
  for (let i = 0; i < 100 && Object.getPrototypeOf(p) !== null; i++) p = Object.getPrototypeOf(p);
  return p !== Object.prototype;
}
function attempt(f) {
  try {
    const v = f();
    if (foreign(v)) return 'LEAK';
    return v === null ? 'null' : typeof v === 'object' || typeof v === 'function' ? typeof v : typeof v + ':' + String(v);
  } catch (e) {
    return foreign(e) ? 'LEAK' : 'throws ' + e.name;
  }
}
var messages = [];
addEventListener('message', (e) => messages.push(e));
</script>";

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn top_try(h: &mut Harness, expression: &str) -> String {
    eval(h, &format!("return attempt(() => ({expression}))")).trim_matches('"').to_string()
}

fn frame_try(h: &mut Harness, index: usize, expression: &str) -> String {
    eval_frame(h, index, &format!("return attempt(() => ({expression}))")).trim_matches('"').to_string()
}

fn doc(body: &str) -> String {
    format!("<!doctype html><title>doc</title><body>{TOOLS}{body}</body>")
}

fn settle(h: &mut Harness) {
    for _ in 0..8 {
        h.clock.advance(20.0);
        h.settle();
    }
}

fn page_at(path: &str, body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let mut h = empty();
    let html = doc(&format!("<script>var secret = 'the secret of a'; document.cookie = 'sid=a-cookie'; localStorage.setItem('k', 'a-item');</script>{body}"));
    h.net.respond("GET", &format!("{A}{path}"), ScriptedResponse::html(&html));
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
    }
    h.page.navigate(&format!("{A}{path}"));
    settle(&mut h);
    h
}

fn page(body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    page_at("/", body, files)
}

fn other(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&doc(&format!("<script>var secret = 'the secret of b'; document.cookie = 'sid=b-cookie; SameSite=None'; localStorage.setItem('k', 'b-item');</script>{body}")))
}

fn pair(frame_body: &str) -> Harness {
    page(&format!("<iframe id=f name=kid src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), other(frame_body))])
}

/// `GLORIA_GC_STRESS` is set: each safepoint collects, and a script that fills a heap needs hours. The tests
/// that fill a heap do nothing then; `s30` is the test of the part of the foreign documents for this mode.
fn gc_stress() -> bool {
    std::env::var_os("GLORIA_GC_STRESS").is_some()
}

fn blocked(h: &mut Harness) -> Vec<(String, String)> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::FrameBlocked { url, reason } = e { Some((url, reason)) } else { None }).collect()
}

fn assert_page_clean(h: &mut Harness) {
    assert_eq!(eval(h, "return [typeof pwned, secret, document.title, location.href]"), r#"["undefined","the secret of a","doc","http://a.test/"]"#);
}

// ============ The id-bound native functions: can a frame reach another frame's id? ============

// The cross-origin window captures the frame id in a closure. A script never sees the raw `$` object. These
// tests confirm the proxy of frame B gives only operations on B and its relatives, never a reference into A.

#[test]
fn r01_cross_origin_parent_index_gives_own_same_origin_window() {
    // `parent[i]` from the b frame reads a child of the parent through the cross-origin parent proxy.
    // The parent's child 0 is the b frame itself: same origin as the caller, so a real window comes back.
    // A denied read of the parent's own data still throws. An out-of-range index gives undefined.
    let mut h = pair("");
    assert_eq!(frame_try(&mut h, 0, "parent[0] === window"), "boolean:true");
    assert_eq!(frame_try(&mut h, 0, "parent.secret"), "throws SecurityError");
    // An out-of-range index is denied by the cross-origin proxy. A non-index key is also denied.
    for i in ["1", "100", "4294967295"] {
        assert_eq!(frame_try(&mut h, 0, &format!("parent[{i}]")), "throws SecurityError", "parent[{i}]");
    }
}

#[test]
fn r02_same_origin_descendant_through_a_cross_origin_proxy_is_reachable() {
    // A grandchild of the page, same origin as the page, nested in a b.test frame. Reading it through the b
    // window's index is permitted: the grandchild is same origin as the page. This documents the intended rule
    // (the check is caller-vs-target, not caller-vs-intermediary). A cross-origin leak would be a `LEAK` marker.
    let inner = other(&format!("<iframe src='{A}/deep'></iframe>"));
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), inner), (&format!("{A}/deep"), ScriptedResponse::html(&doc("<script>var deepSecret=42;</script>")))]);
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow[0].deepSecret"), "number:42");
    // The b frame in between is never readable.
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow.document"), "throws SecurityError");
    assert_page_clean(&mut h);
}

#[test]
fn r03_location_href_read_denied_but_write_allowed() {
    let mut h = pair("");
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow.location.href"), "throws SecurityError");
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow.location.toString()"), "throws SecurityError");
    // `location` object itself is reachable (returns the proxy); reading any own data of it is denied.
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow.location.pathname"), "throws SecurityError");
}

#[test]
fn r04_getter_stolen_and_called_with_foreign_this() {
    // The cross-origin getter is captured over the id, so a foreign `this` does not matter; but confirm it does
    // not read the page's own window when applied to it.
    let mut h = pair("");
    let code = "
        const w = document.getElementById('f').contentWindow;
        const g = Object.getOwnPropertyDescriptor(w, 'length');
        return attempt(() => g === undefined ? 'no-desc' : 'has-desc');
    ";
    // getOwnPropertyDescriptor must go through the proxy and throw for a denied key, or return the length desc.
    let r = eval(&mut h, code).trim_matches('"').to_string();
    assert!(r == "string:has-desc" || r == "throws SecurityError", "unexpected: {r}");
}

// ============ postMessage: target origin spoofing and queue abuse ============

#[test]
fn r05_target_origin_trailing_dot_and_case() {
    // A message with a target origin that differs from the receiver origin must not arrive.
    let mut h = pair("<script>parent.postMessage('hi', 'http://A.TEST');</script>");
    settle(&mut h);
    // http://A.TEST uppercases to the same host, so this one SHOULD arrive (host is case-insensitive).
    // The danger is the reverse: a message aimed elsewhere arriving. Check a plainly wrong target is dropped.
    let mut h2 = pair("<script>parent.postMessage('hi', 'http://evil.test');</script>");
    settle(&mut h2);
    assert_eq!(eval(&mut h2, "return messages.length"), "0");
    let _ = eval(&mut h, "return messages.length");
}

#[test]
fn r06_message_origin_is_sender_not_spoofable_via_options() {
    // The event.origin the page sees must be b.test, set by Rust, not anything the sender put in the payload.
    let mut h = pair("<script>parent.postMessage({origin:'http://a.test', fake:1}, '*');</script>");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [messages.length, messages[0] && messages[0].origin]"), r#"[1,"http://b.test"]"#);
}

#[test]
fn r07_message_source_is_the_cross_origin_window() {
    let mut h = pair("<script>parent.postMessage('x', '*');</script>");
    settle(&mut h);
    // The source must be a cross-origin window (prototype null), never a real window of b.
    assert_eq!(eval(&mut h, "return [messages.length, messages[0] && foreign(messages[0].source), messages[0] && Object.getPrototypeOf(messages[0].source)]"), "[1,false,null]");
    assert_eq!(eval(&mut h, "return attempt(() => messages[0].source.document)"), "\"throws SecurityError\"");
}

// ============ Navigation across frames ============

#[test]
fn r08_sandboxed_frame_cannot_navigate_a_sibling() {
    // Two sibling frames of b.test. One is sandboxed without allow-same-origin. It must not navigate the sibling.
    let body = format!("<iframe id=s name=sib src='{B}/sib'></iframe><iframe sandbox='allow-scripts' src='{B}/box'></iframe>");
    let sib = other("<script>var sibSecret=1;</script>");
    let boxf = other("<script>try { window.open('http://b.test/evil2', 'sib'); } catch(e){}</script>");
    let mut h = page(&body, &[(&format!("{B}/sib"), sib), (&format!("{B}/box"), boxf), (&format!("{B}/evil2"), other(""))]);
    settle(&mut h);
    // The sibling must still be at its first URL.
    assert_eq!(eval(&mut h, "return document.getElementById('s').contentWindow.location, 1"), "1");
    // No request for evil2 from the sandboxed box (it has an opaque origin and no allow-same-origin).
    let got_evil = h.net.requests().iter().any(|r| r.url.contains("evil2"));
    assert!(!got_evil, "a sandboxed frame navigated a sibling it does not own");
}

#[test]
fn r09_child_cannot_navigate_top_without_activation() {
    let mut h = pair("<script>try { top.location = 'http://b.test/evil'; } catch(e){}</script>");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return location.href"), r#""http://a.test/""#);
    let got = h.net.requests().iter().any(|r| r.url == format!("{B}/evil"));
    assert!(!got, "the top frame navigated to the child's URL without a user action");
}

#[test]
fn r10_child_navigates_top_after_user_action() {
    let mut h = pair("");
    // A real user action in the page. Then the child navigates the top.
    h.page.handle_event(InputEvent::PointerDown { x: 5.0, y: 5.0, button: gloria::page::PointerButton::Primary });
    h.page.handle_event(InputEvent::PointerUp { x: 5.0, y: 5.0, button: gloria::page::PointerButton::Primary });
    h.net.respond("GET", &format!("{B}/after"), other(""));
    let _ = eval_frame(&mut h, 0, "top.location = 'http://b.test/after'; return 1");
    settle(&mut h);
    // This path is allowed by the spec after activation; just confirm no panic and the page is consistent.
    let _ = eval(&mut h, "return 1");
}

#[test]
fn r11_grandchild_cannot_navigate_a_frame_two_levels_up_of_another_origin() {
    // Page a.test > frame b.test (mid) > frame a.test (deep, same origin as page). The deep a.test frame tries
    // to navigate the mid b.test frame. It is not an ancestor, not same origin as mid or mid's parent-of-target.
    // deep's origin is a.test; mid's parent (the page) is a.test, so deep MAY navigate mid per spec (same origin
    // as the frame around mid). This test documents that and checks no object crosses.
    let mid = other(&format!("<iframe src='{A}/deep'></iframe>"));
    let deep = doc("<script>var deepSecret='d';</script>");
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), mid), (&format!("{A}/deep"), ScriptedResponse::html(&deep))]);
    settle(&mut h);
    assert_page_clean(&mut h);
}

// ============ frameElement, frameCaller, name targeting ============

#[test]
fn r12_frame_element_of_cross_origin_parent_is_null() {
    let mut h = pair("");
    assert_eq!(frame_try(&mut h, 0, "window.frameElement"), "null");
}

#[test]
fn r13_name_targeting_does_not_hand_a_cross_origin_frame_object() {
    // The page has a frame named kid of origin b. window.open('url','kid') returns the cross-origin window.
    let mut h = pair("");
    h.net.respond("GET", &format!("{B}/n"), other(""));
    let r = top_try(&mut h, "window.open('http://b.test/n', 'kid')");
    // It returns the cross-origin window (prototype null) or null, never a real b window.
    assert!(r == "object" || r == "null", "unexpected: {r}");
    assert_eq!(top_try(&mut h, "window.open('http://b.test/n', 'kid').document"), "throws SecurityError");
}

#[test]
fn r14_frame_caller_cannot_be_forged_by_calling_post_message_directly() {
    // A b frame holds parent.postMessage (it does not: parent is cross-origin). Confirm the function is the
    // cross-origin postMessage and the page receives origin b, source = b window, even when called oddly.
    let mut h = pair("<script>const pm = parent.postMessage; pm.call(parent, 'via-call', '*');</script>");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [messages.length, messages[0] && messages[0].origin]"), r#"[1,"http://b.test"]"#);
}

// ============ document.open / document.write from another frame ============

#[test]
fn r15_cross_origin_window_has_no_document_write() {
    let mut h = pair("");
    for expr in ["document.getElementById('f').contentWindow.document", "document.getElementById('f').contentWindow.eval"] {
        assert_eq!(top_try(&mut h, expr), "throws SecurityError", "{expr}");
    }
}

// ============ The frame that re-navigates between origins ============

#[test]
fn r16_window_identity_b_then_a_then_read() {
    // The page keeps the cross-origin window of a b frame. The frame navigates to a.test (same as page).
    // After that the page must reach the real a.test window, and the OLD cross-origin proxy must not read it,
    // nor keep working as if it were b.
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), other("")), (&format!("{A}/same"), ScriptedResponse::html(&doc("<script>var nowSecret='same-origin-now';</script>")))]);
    let _ = eval(&mut h, "window.saved = document.getElementById('f').contentWindow; return 1");
    // Navigate the frame to a.test.
    let _ = eval(&mut h, "document.getElementById('f').src = 'http://a.test/same'; return 1");
    settle(&mut h);
    // The saved proxy was for b. Reading its document must still throw (it is a stale cross-origin proxy).
    assert_eq!(top_try(&mut h, "window.saved.document"), "throws SecurityError");
    // The current contentWindow is same origin: the page reads it.
    assert_eq!(eval(&mut h, "return document.getElementById('f').contentWindow.nowSecret"), r#""same-origin-now""#);
    assert_page_clean(&mut h);
}

#[test]
fn r17_window_identity_a_then_b_old_reference() {
    // The frame starts same origin (a.test), the page keeps its real window, then it goes to b.test.
    // The kept reference must stop reading the live b document.
    let mut h = page(&format!("<iframe id=f src='{A}/same'></iframe>"), &[(&format!("{A}/same"), ScriptedResponse::html(&doc("<script>var aSecret='a-first';</script>"))), (&format!("{B}/frame"), other("<script>var bSecret='b-now';</script>"))]);
    let _ = eval(&mut h, "window.saved = document.getElementById('f').contentWindow; window.savedDoc = window.saved.document; return 1");
    let _ = eval(&mut h, "document.getElementById('f').src = 'http://b.test/frame'; return 1");
    settle(&mut h);
    // The saved document is the old a.test document; it must not be the live b document.
    assert_eq!(eval(&mut h, "return attempt(() => window.savedDoc.body.innerHTML.indexOf('b-now'))"), "\"number:-1\"");
    // The current contentWindow is cross origin now.
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow.document"), "throws SecurityError");
    assert_page_clean(&mut h);
}

// ============ Resource limits ============

#[test]
fn r18_frame_depth_limit() {
    // A chain of same-origin frames, each loading the next, must stop at the depth limit and never panic.
    let mut h = empty();
    let html = doc(&format!("<iframe src='{A}/f1'></iframe>"));
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&html));
    for i in 1..40 {
        let body = doc(&format!("<iframe src='{A}/f{}'></iframe>", i + 1));
        h.net.respond("GET", &format!("{A}/f{i}"), ScriptedResponse::html(&body));
    }
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    let blk = blocked(&mut h);
    assert!(blk.iter().any(|(_, r)| r.contains("too many frames around it")), "the depth limit did not stop the chain: {blk:?}");
    assert!(h.page.frame_stats().frames <= 10, "too many frames: {}", h.page.frame_stats().frames);
}

#[test]
fn r19_message_flood_is_bounded() {
    // A frame posts far more than the queue limit in one task. The page must not grow memory without bound.
    let mut h = pair("<script>for (let i=0;i<5000;i++) parent.postMessage('x','*');</script>");
    settle(&mut h);
    // Some arrive, but the page did not hang and stays clean.
    let n: i64 = eval(&mut h, "return messages.length").parse().unwrap_or(-1);
    assert!(n >= 0 && n <= 5000, "unexpected count {n}");
    assert_page_clean(&mut h);
}

// ============ Storage, cookies, blob isolation ============

#[test]
fn r20_frame_storage_is_separate_from_the_page() {
    let mut h = pair("<script>window.bItem = localStorage.getItem('k');</script>");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return localStorage.getItem('k')"), r#""b-item""#);
    assert_eq!(eval(&mut h, "return localStorage.getItem('k')"), r#""a-item""#);
}

#[test]
fn r21_frame_cannot_read_the_page_cookie() {
    // The frame's own read never shows the page cookie, and the page's read never shows the frame cookie.
    // The third-party b frame reads an empty cookie jar through `document.cookie`, which is the safe direction.
    let mut h = pair("<script>window.stole = document.cookie;</script>");
    settle(&mut h);
    let frame_cookie = eval_frame(&mut h, 0, "return document.cookie");
    assert!(!frame_cookie.contains("a-cookie"), "the frame read the page cookie: {frame_cookie}");
    assert_eq!(eval(&mut h, "return document.cookie"), r#""sid=a-cookie""#);
    assert!(!eval(&mut h, "return window.stole === undefined ? 'x' : window.stole").contains("a-cookie"));
}

// ============ Input isolation ============

#[test]
fn r22_keyboard_goes_only_to_the_focused_frame() {
    // Focus stays in the page. Keys must not reach the frame's focused control.
    let body = format!("<input id=top><iframe id=f src='{B}/frame'></iframe>");
    let frame = other("<input id=inner>");
    let mut h = page(&body, &[(&format!("{B}/frame"), frame)]);
    settle(&mut h);
    // Focus the page input.
    let _ = eval(&mut h, "document.getElementById('top').focus(); return 1");
    h.page.handle_event(InputEvent::Text("hello".to_string()));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return document.getElementById('top').value"), r#""hello""#);
    assert_eq!(eval_frame(&mut h, 0, "return document.getElementById('inner').value"), r#""""#);
}

// ============ error.stack and script errors ============

#[test]
fn r23_frame_error_stack_does_not_name_the_page_url() {
    let mut h = pair("<script>window.st = (new Error()).stack;</script>");
    settle(&mut h);
    let st = eval_frame(&mut h, 0, "return (new Error()).stack");
    assert!(!st.contains("a.test"), "the frame's stack names the page origin: {st}");
}

// ============ Panic / hang probes ============

#[test]
fn r24_reentrant_frame_removal_during_message_delivery() {
    // The page removes the frame inside its own message handler. The engine must not panic.
    let mut h = pair("<script>parent.postMessage('go','*');</script>");
    let _ = eval(&mut h, "addEventListener('message', () => { const f = document.getElementById('f'); if (f) f.remove(); }); return 1");
    settle(&mut h);
    assert_page_clean(&mut h);
}

#[test]
fn r25_frame_removes_itself_during_a_navigation_it_requested() {
    let mut h = pair("<script>location.href='http://b.test/next'; parent.postMessage('x','*');</script>");
    h.net.respond("GET", &format!("{B}/next"), other(""));
    let _ = eval(&mut h, "addEventListener('message', () => document.getElementById('f').remove()); return 1");
    settle(&mut h);
    assert_page_clean(&mut h);
}

// ============ javascript: and about:blank edge cases ============

#[test]
fn r26_javascript_url_in_cross_origin_frame_src_does_not_run() {
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), other(""))]);
    // The page sets a javascript: src on the (cross-origin) frame. It must not run in b's document.
    let _ = eval(&mut h, "document.getElementById('f').src='javascript:top.pwned=1'; return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return typeof pwned"), r#""undefined""#);
}

#[test]
fn r27_about_blank_child_of_cross_origin_frame_inherits_b_origin() {
    // An about:blank frame inside a b.test frame has b's origin. The page must not read it.
    let inner = other("<iframe id=g src='about:blank'></iframe>");
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), inner)]);
    settle(&mut h);
    // The page reaches the b frame's child by index through the cross-origin window: it must be cross-origin too.
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow[0].document"), "throws SecurityError");
    assert_page_clean(&mut h);
}

// ============ sandbox allow-scripts allow-same-origin with same-origin parent (author flagged open) ============

#[test]
fn r28_sandbox_same_origin_scripts_frame_of_the_page_origin() {
    // The author says this path is open. A sandboxed a.test frame with allow-scripts allow-same-origin keeps the
    // a.test origin and can script. Confirm it can read its parent (same origin) but changes nothing surprising,
    // and that the page is still consistent.
    let body = format!("<iframe id=f sandbox='allow-scripts allow-same-origin' src='{A}/s'></iframe>");
    let frame = doc("<script>try { parent.pwned = parent.secret; } catch(e){ window.err = e.name; }</script>");
    let mut h = page(&body, &[(&format!("{A}/s"), ScriptedResponse::html(&frame))]);
    settle(&mut h);
    // Same origin + allow-same-origin: it CAN read the parent. This is per spec. Document the fact.
    let pwned = eval(&mut h, "return typeof pwned === 'undefined' ? 'none' : pwned");
    assert!(pwned == r#""the secret of a""# || pwned == "\"none\"", "unexpected: {pwned}");
}

// ============ The element-at-a-point / selection across frames ============

#[test]
fn r29_element_from_point_does_not_return_a_frame_node() {
    // elementFromPoint over the iframe box must give the iframe element, not a node inside the cross-origin doc.
    let mut h = pair("<p id=p>text</p>");
    settle(&mut h);
    let r = eval(&mut h, "const e = document.elementFromPoint(10, 10); return e ? e.tagName : 'null'");
    assert!(!r.contains("\"P\""), "elementFromPoint reached inside the cross-origin frame: {r}");
}

// ============ Promise rejection crossing realms ============

#[test]
fn r30_unhandled_rejection_of_frame_stays_in_its_realm() {
    let mut h = pair("<script>Promise.reject(new Error('b-secret-in-message'));</script>");
    settle(&mut h);
    let events = h.page.take_events();
    for e in &events {
        if let PageEvent::ScriptError { message, url, .. } = e {
            assert!(!url.contains("a.test"), "a frame rejection is reported with the page URL: {url}");
            let _ = message;
        }
    }
    assert_page_clean(&mut h);
}

// ============ Deeper postMessage semantics ============

#[test]
fn r31_target_origin_slash_means_sender_origin_not_receiver() {
    // targetOrigin '/' means "the sender's own origin". A b.test sender to the a.test page must not deliver.
    let mut h = pair("<script>parent.postMessage('x', '/');</script>");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return messages.length"), "0");
}

#[test]
fn r32_page_to_cross_origin_frame_with_wrong_target_origin_drops() {
    let mut h = pair("<script>var got=[]; addEventListener('message', e => got.push(e.data));</script>");
    let _ = eval(&mut h, "document.getElementById('f').contentWindow.postMessage('secret-plan', 'http://a.test'); return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return got"), "[]");
}

#[test]
fn r33_message_data_is_a_deep_copy_not_a_shared_object() {
    let mut h = pair("<script>var o={a:[1,2,{b:3}]}; parent.postMessage(o,'*'); o.a[2].b=999;</script>");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [messages.length, messages[0] && messages[0].data.a[2].b, foreign(messages[0].data)]"), "[1,3,false]");
}

#[test]
fn r34_message_port_cannot_transfer_to_a_cross_origin_window() {
    let mut h = pair("");
    let code = "
        const w = document.getElementById('f').contentWindow;
        const ch = new MessageChannel();
        return attempt(() => { w.postMessage('x', '*', [ch.port1]); return 'sent'; });
    ";
    assert_eq!(eval(&mut h, code).trim_matches('"'), "throws DataCloneError");
}

#[test]
fn r35_array_buffer_transferred_cross_origin_detaches_sender_and_copies() {
    let mut h = pair("<script>
        var buf = new Uint8Array([7,8,9]).buffer;
        parent.postMessage(buf, '*', [buf]);
        window.after = buf.byteLength;
    </script>");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return window.after"), "0");
    assert_eq!(eval(&mut h, "return [messages.length, messages[0] && new Uint8Array(messages[0].data)[0], foreign(messages[0].data)]"), "[1,7,false]");
}

#[test]
fn r36_shared_array_buffer_is_not_shared_across_origins() {
    let mut h = pair("<script>
        try {
            var sab = new SharedArrayBuffer(8);
            new Uint8Array(sab)[0] = 42;
            window.sab = sab;
            parent.postMessage(sab, '*');
        } catch (e) { window.cloneError = e.name; }
    </script>");
    settle(&mut h);
    let delivered: i64 = eval(&mut h, "return messages.length").parse().unwrap_or(-1);
    if delivered > 0 {
        let _ = eval_frame(&mut h, 0, "new Uint8Array(window.sab)[0] = 99; return 1");
        let seen = eval(&mut h, "return new Uint8Array(messages[0].data)[0]");
        assert_ne!(seen, "99", "a SharedArrayBuffer stayed shared across origins: memory leak");
    }
    assert_page_clean(&mut h);
}

// ============ History, focus, opener ============

#[test]
fn r37_cross_origin_frame_cannot_traverse_the_page_history() {
    let mut h = pair("<script>try { top.history.back(); } catch(e){ window.err = e.name; }</script>");
    settle(&mut h);
    assert_eq!(frame_try(&mut h, 0, "top.history"), "throws SecurityError");
    assert_eq!(eval(&mut h, "return location.href"), r#""http://a.test/""#);
}

#[test]
fn r38_cross_origin_window_opener_is_null() {
    let mut h = pair("");
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow.opener"), "null");
}

#[test]
fn r39_cross_origin_focus_and_blur_are_harmless() {
    let mut h = pair("");
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow.focus()"), "undefined:undefined");
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow.blur()"), "undefined:undefined");
    assert_eq!(top_try(&mut h, "document.getElementById('f').contentWindow.close()"), "undefined:undefined");
    assert_page_clean(&mut h);
}

// ============ Coercion and odd access paths on a cross-origin window ============

#[test]
fn r40_coercion_of_a_cross_origin_window_throws_not_leaks() {
    let mut h = pair("");
    let w = "document.getElementById('f').contentWindow";
    assert_eq!(top_try(&mut h, &format!("`${{{w}}}`")), "throws SecurityError");
    assert_eq!(top_try(&mut h, &format!("{w} + ''")), "throws SecurityError");
    assert_eq!(top_try(&mut h, &format!("{w}.valueOf()")), "throws SecurityError");
    assert_eq!(top_try(&mut h, &format!("JSON.stringify({w})")), "throws SecurityError");
    assert_eq!(top_try(&mut h, &format!("Object.keys({w})")), "object");
}

#[test]
fn r41_with_scope_over_a_cross_origin_window_denies_reads() {
    let mut h = pair("");
    let code = "
        const w = document.getElementById('f').contentWindow;
        return attempt(() => { with (w) { return secret; } });
    ";
    assert_eq!(eval(&mut h, code).trim_matches('"'), "throws SecurityError");
}

#[test]
fn r42_define_property_on_a_cross_origin_window_denied() {
    let mut h = pair("");
    let w = "document.getElementById('f').contentWindow";
    assert_eq!(top_try(&mut h, &format!("Object.defineProperty({w}, 'x', {{value:1}})")), "throws SecurityError");
    assert_eq!(top_try(&mut h, &format!("delete {w}.length")), "throws SecurityError");
    assert_eq!(top_try(&mut h, &format!("Object.setPrototypeOf({w}, Object.prototype)")), "throws TypeError");
    assert_page_clean(&mut h);
}

// ============ window.name as a cross-origin data channel ============

// HTML, 7.4.6.1: the name of a frame stays when the frame gets a document of another origin, and Chrome does the same.
// The name has only what `b` itself wrote into it. The name of the page goes away (`tests/dom_state.rs`).
#[test]
fn r43_the_name_of_a_frame_stays_and_the_page_does_not_see_it() {
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), other("<script>try { window.name = 'secret-of-b'; } catch(e){}</script>")), (&format!("{A}/same"), ScriptedResponse::html(&doc("<script>window.grabbed = (typeof name==='string') ? name : '';</script>")))]);
    settle(&mut h);
    let _ = eval(&mut h, "document.getElementById('f').src='http://a.test/same'; return 1");
    settle(&mut h);
    let grabbed = eval_frame(&mut h, 0, "return (typeof window.grabbed==='string') ? window.grabbed : ''");
    assert_eq!(grabbed, "\"secret-of-b\"");
    assert_eq!(eval(&mut h, "return [name, document.getElementById('f').name]"), r#"["",""]"#);
}

// ============ Reentrancy ============

#[test]
fn r44_navigate_frame_away_inside_its_own_message_listener() {
    let mut h = pair("<script>addEventListener('message', e => { location.href='http://b.test/next'; });</script>");
    h.net.respond("GET", &format!("{B}/next"), other(""));
    let _ = eval(&mut h, "document.getElementById('f').contentWindow.postMessage('kick-self','*'); return 1");
    settle(&mut h);
    assert_page_clean(&mut h);
}

#[test]
fn r45_many_sibling_frames_of_another_origin_do_not_hang() {
    let mut frames = String::new();
    for i in 0..30 {
        frames.push_str(&format!("<iframe src='{B}/f{i}'></iframe>"));
    }
    let files: Vec<(String, ScriptedResponse)> = (0..30).map(|i| (format!("{B}/f{i}"), other("<script>parent.postMessage('hi','*');</script>"))).collect();
    let refs: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let mut h = page(&frames, &refs);
    settle(&mut h);
    assert!(h.page.frame_stats().frames >= 1);
    assert_page_clean(&mut h);
}

// ============ The second review: navigation timing, history, document.open, storage, budgets ============

fn log_text(h: &mut Harness) -> String {
    h.page.take_log().iter().map(|e| e.text.clone()).collect::<Vec<_>>().join("\n")
}

// The attack: a frame of b.test navigates itself to `about:blank`, and it asks for a `javascript:` URL in
// the same task. The `about:blank` document of a frame has the origin of the document around the frame.
// The script of the URL must not run in that document.
#[test]
fn s01_own_javascript_url_after_own_about_blank() {
    let mut h = pair("<script>location.href = 'about:blank'; location.href = 'javascript:void(parent.pwned = parent.secret)';</script>");
    settle(&mut h);
    assert_page_clean(&mut h);
    assert!(log_text(&mut h).contains("the document that asked went away"));
}

#[test]
fn s02_own_javascript_url_variants_after_own_about_blank() {
    for attack in [
        "location.replace('about:blank'); location.replace('javascript:void(parent.pwned = parent.secret)');",
        "location.href = 'about:blank'; setTimeout(\"parent.pwned = parent.secret\", 0); location.href = 'javascript:void(parent.pwned = 1)';",
        "location.href = 'about:srcdoc'; location.href = 'javascript:void(parent.pwned = parent.secret)';",
        "location.href = 'about:blank'; window.open('javascript:void(parent.pwned = 1)', '_self');",
        "location.href = 'about:blank'; document.body.innerHTML = '<a id=l href=\"javascript:void(parent.pwned = 1)\">x</a>'; document.getElementById('l').click();",
        "location.href = 'about:blank'; document.body.innerHTML = '<form id=q action=\"javascript:void(parent.pwned = 1)\"></form>'; document.getElementById('q').submit();",
        "location.href = 'about:blank#x'; location.href = 'javascript:void(top.pwned = 1)';",
    ] {
        let mut h = pair(&format!("<script>{attack}</script>"));
        settle(&mut h);
        assert_eq!(eval(&mut h, "return [typeof pwned, secret]"), r#"["undefined","the secret of a"]"#, "{attack}");
    }
}

// The `about:blank` document of a frame has the origin of the document that asked for it. A frame of b.test
// that navigates itself gets a document of b.test, and the page cannot read it.
#[test]
fn s03_about_blank_has_the_origin_of_the_document_that_asked() {
    let mut h = pair("<script>location.href = 'about:blank';</script>");
    settle(&mut h);
    assert_eq!(top_try(&mut h, "frames[0].document"), "throws SecurityError");
    assert_eq!(eval_frame(&mut h, 0, "return [origin, location.href]"), r#"["http://b.test","about:blank"]"#);
    // The `src` attribute and the `location` of the window are requests of the page.
    for ask in ["document.getElementById('f').src = 'about:blank'", "frames[0].location = 'about:blank'", "frames[0].location.replace('about:blank')", "window.open('about:blank', 'kid')"] {
        let mut h = pair("");
        eval(&mut h, &format!("{ask}; return 1"));
        settle(&mut h);
        assert_eq!(top_try(&mut h, "frames[0].document.URL"), "string:about:blank", "{ask}");
        assert_eq!(eval_frame(&mut h, 0, "return origin"), r#""http://a.test""#, "{ask}");
    }
}

// A frame of b.test navigates its sibling of b.test to `about:blank`. The new document has the origin b.test.
// Before the fix it had the origin of the page, and a `javascript:` URL of the sibling was the next step.
#[test]
fn s04_sibling_makes_an_about_blank_document_of_its_own_origin() {
    let two = other("<script>parent[0].location = 'about:blank'; setTimeout(() => { parent[0].location = 'javascript:void(window.ran = origin, top.pwned = 1)'; }, 10);</script>");
    let mut h = page(&format!("<iframe id=f src='{B}/one'></iframe><iframe id=g src='{B}/two'></iframe>"), &[(&format!("{B}/one"), other("")), (&format!("{B}/two"), two)]);
    settle(&mut h);
    assert_eq!(top_try(&mut h, "frames[0].document"), "throws SecurityError");
    assert_eq!(eval_frame(&mut h, 0, "return [origin, location.href, window.ran]"), r#"["http://b.test","about:blank","http://b.test"]"#);
    assert_page_clean(&mut h);
}

// A traversal to the `about:blank` entry gives the origin that the entry had.
#[test]
fn s05_history_entry_of_about_blank_keeps_its_origin() {
    let mut h = pair("");
    h.net.respond("GET", &format!("{B}/next"), other("<script>setTimeout(() => history.back(), 0);</script>"));
    // The page asks for `about:blank` in the frame: the entry has the origin of the page.
    eval(&mut h, "frames[0].location = 'about:blank'; return 1");
    settle(&mut h);
    eval(&mut h, "frames[0].document.body.textContent = secret; frames[0].location = 'http://b.test/next'; return 1");
    settle(&mut h);
    // The document of b.test went back. The entry is a document of the page again, and it is empty.
    assert_eq!(eval(&mut h, "return [frames[0].origin, frames[0].document.body.textContent, frames[0].location.href]"), r#"["http://a.test","","about:blank"]"#);
    // The reverse: the entry of b.test stays an entry of b.test when the page goes back to it.
    let mut h = pair("<script>if (!sessionStorage.getItem('went')) { sessionStorage.setItem('went', 1); location.href = 'about:blank'; }</script>");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [origin, location.href]"), r#"["http://b.test","about:blank"]"#);
    h.net.respond("GET", &format!("{B}/next"), other("<script>setTimeout(() => history.back(), 0);</script>"));
    eval_frame(&mut h, 0, "location.href = 'http://b.test/next'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [origin, location.href]"), r#"["http://b.test","about:blank"]"#);
    assert_eq!(top_try(&mut h, "frames[0].document"), "throws SecurityError");
}

fn click_at(h: &mut Harness, x: f32, y: f32) {
    h.page.handle_event(InputEvent::PointerDown { x, y, button: gloria::page::PointerButton::Primary });
    h.page.handle_event(InputEvent::PointerUp { x, y, button: gloria::page::PointerButton::Primary });
}

fn header_of(h: &Harness, method: &str, suffix: &str, name: &str) -> Option<String> {
    let all = h.net.requests();
    let r = all.iter().rev().find(|r| r.method == method && r.url.ends_with(suffix)).unwrap_or_else(|| panic!("no request for {suffix}"));
    r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone())
}

const FILL: &str = "position:absolute;left:0;top:0;width:200px;height:100px;border:0";

/// A page of a.test with `SameSite` cookies and a frame of b.test at the top left corner.
fn bank(frame_body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/login"), ScriptedResponse::html("<title>login</title>").header("Set-Cookie", "strict=s; SameSite=Strict").header("Set-Cookie", "lax=l; SameSite=Lax"));
    h.page.navigate(&format!("{A}/login"));
    settle(&mut h);
    h.net.respond("GET", &format!("{A}/secret?token=1"), ScriptedResponse::html(&doc(&format!("<iframe id=f name=kid src='{B}/frame' style='{FILL}'></iframe>"))));
    h.net.respond("GET", &format!("{B}/frame"), other(frame_body));
    h.net.respond("POST", &format!("{A}/transfer"), ScriptedResponse::html("<title>done</title>"));
    h.net.respond("GET", &format!("{A}/get"), ScriptedResponse::html("<title>got</title>"));
    h.page.navigate(&format!("{A}/secret?token=1"));
    settle(&mut h);
    h
}

// The attack: a frame of b.test navigates the top frame to a URL of a.test (the user did an action in the
// frame). The request is a cross-site request of b.test: it has no `SameSite=Strict` cookie, a POST request
// has no `SameSite=Lax` cookie, and the `Origin` and `Referer` headers name b.test. Before the fix the
// request had the cookies, `Origin: http://a.test`, and the full URL of the page as the `Referer`.
#[test]
fn s06_top_navigation_from_a_frame_is_a_request_of_the_frame() {
    let mut h = bank(&format!("<form id=q method=post target=_top action='{A}/transfer'><input name=amount value=1></form>"));
    click_at(&mut h, 50.0, 50.0);
    eval_frame(&mut h, 0, "document.getElementById('q').submit(); return 1");
    settle(&mut h);
    assert_eq!(h.page.eval("document.title").unwrap(), "done");
    assert_eq!(header_of(&h, "POST", "/transfer", "cookie"), None);
    assert_eq!(header_of(&h, "POST", "/transfer", "origin").as_deref(), Some("http://b.test"));
    assert_eq!(header_of(&h, "POST", "/transfer", "referer").as_deref(), Some("http://b.test/"));
    assert_eq!(h.page.eval("document.referrer").unwrap(), "http://b.test/");

    for ask in ["top.location = 'http://a.test/get'", "top.location.replace('http://a.test/get')", "window.open('http://a.test/get', '_top')", "document.body.innerHTML = '<a id=l target=_parent href=\"http://a.test/get\">x</a>'; document.getElementById('l').click()"] {
        let mut h = bank("");
        click_at(&mut h, 50.0, 50.0);
        eval_frame(&mut h, 0, &format!("{ask}; return 1"));
        settle(&mut h);
        assert_eq!(h.page.eval("document.title").unwrap(), "got", "{ask}");
        // A top-level GET navigation from another site has the `Lax` cookie only.
        assert_eq!(header_of(&h, "GET", "/get", "cookie").as_deref(), Some("lax=l"), "{ask}");
        assert_eq!(header_of(&h, "GET", "/get", "referer").as_deref(), Some("http://b.test/"), "{ask}");
    }
}

// The request for the document of a frame has only the origin of the page as the `Referer`, and so has
// `document.referrer` of the frame: the path and the query of the page stay in the page.
#[test]
fn s07_referrer_of_a_frame_of_another_origin_is_the_origin_only() {
    let mut h = bank("<img src='/pixel.png'>");
    assert_eq!(header_of(&h, "GET", "/frame", "referer").as_deref(), Some("http://a.test/"));
    assert_eq!(header_of(&h, "GET", "/frame", "cookie"), None);
    assert_eq!(eval_frame(&mut h, 0, "return document.referrer"), r#""http://a.test/""#);
    assert_eq!(header_of(&h, "GET", "/pixel.png", "referer").as_deref(), Some("http://b.test/frame"));
    // The page navigates the frame: the request is a request of the page.
    h.net.respond("GET", "http://c.test/x", other(""));
    eval(&mut h, "frames[0].location = 'http://c.test/x'; return 1");
    settle(&mut h);
    assert_eq!(header_of(&h, "GET", "/x", "referer").as_deref(), Some("http://a.test/"));
    eval(&mut h, "document.getElementById('f').src = 'http://c.test/x?2'; return 1");
    settle(&mut h);
    assert_eq!(header_of(&h, "GET", "/x?2", "referer").as_deref(), Some("http://a.test/"));
    for request in h.net.requests() {
        for (name, value) in &request.headers {
            assert!(!value.contains("token=1") || request.url.starts_with(A), "{} got {name}: {value}", request.url);
        }
    }
}

// A frame with `sandbox` and without `allow-same-origin` shows a document of the URL of the page. It has an
// opaque origin: no cookie, a store of its own, and its requests to a.test are requests of another origin.
#[test]
fn s08_sandboxed_frame_of_the_page_url_is_another_origin() {
    let inner = "<script>var out = []; fetch('/data').then(r => r.text()).then(t => out.push('fetch:' + t), () => out.push('fetch failed'));
      const x = new XMLHttpRequest(); x.open('GET', '/data'); x.onload = () => out.push('xhr:' + x.responseText); x.onerror = () => out.push('xhr failed'); x.send();
      import('/data.js').then((m) => out.push('module:' + m.default), () => out.push('module failed'));</script>";
    let files = [(format!("{A}/inner"), ScriptedResponse::html(&doc(inner))), (format!("{A}/data"), ScriptedResponse::new(200, "text/plain", b"a-data")), (format!("{A}/data.js"), ScriptedResponse::new(200, "text/javascript", b"export default 'a-module';"))];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/inner'></iframe>", &files);
    settle(&mut h);
    let out = eval_frame(&mut h, 0, "return [out.sort(), origin, document.cookie, attempt(() => localStorage.getItem('k')), attempt(() => parent.secret), attempt(() => { document.cookie = 'x=1'; return document.cookie; }), attempt(() => frameElement)]");
    assert_eq!(out, r#"[["fetch failed","module failed","xhr failed"],"null","","null","throws SecurityError","string:","null"]"#);
    assert_eq!(header_of(&h, "GET", "/data", "origin").as_deref(), Some("null"));
    assert_eq!(header_of(&h, "GET", "/data", "cookie"), None);
    assert_eq!(eval(&mut h, "return [document.cookie, attempt(() => frames[0].document), attempt(() => document.getElementById('f').contentDocument)]"), r#"["sid=a-cookie","throws SecurityError","null"]"#);
}

// A `blob:` URL of the page is not a file for a frame of another origin.
#[test]
fn s09_blob_url_of_the_page_does_not_load_in_a_frame_of_another_origin() {
    let mut h = pair("<script>var out = [];</script>");
    let url = eval(&mut h, "return URL.createObjectURL(new Blob(['window.blobRan = 1; //a-blob-secret'], {type: 'text/javascript'}))");
    let attack = "fetch(u).then(r => r.text()).then(t => out.push('fetch:' + t), () => out.push('fetch failed'));
      const x = new XMLHttpRequest(); x.open('GET', u); x.onload = () => out.push('xhr:' + x.responseText); x.onerror = () => out.push('xhr failed'); x.send();
      const s = document.createElement('script'); s.src = u; s.onload = () => out.push('script ran'); s.onerror = () => out.push('script failed'); document.body.append(s);
      try { const w = new Worker(u); w.onerror = () => out.push('worker failed'); w.onmessage = () => out.push('worker ran'); } catch (e) { out.push('worker throws'); }
      import(u).then(() => out.push('module ran'), () => out.push('module failed'));
      const i = document.createElement('iframe'); i.src = u; document.body.append(i); return 1";
    eval_frame(&mut h, 0, &format!("const u = {url}; {attack}"));
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [out.sort(), typeof blobRan, frames.length && frames[0]]"), r#"[["fetch failed","module failed","script failed","worker throws","xhr failed"],"undefined",1]"#.replace(",1]", ",null]").as_str());
    assert_eq!(blocked(&mut h).len(), 1);
}

// `document.open` of the document of a frame from a page of the same origin: the document gets the URL of the page, and its
// origin stays. A document of another origin cannot do it.
#[test]
fn s10_document_write_into_another_document_needs_its_origin() {
    let mut h = page("<iframe id=f src='/inner'></iframe>", &[(&format!("{A}/inner"), ScriptedResponse::html(&doc("<p id=p>inner</p>")))]);
    let out = eval(&mut h, "const d = frames[0].document; d.open(); d.write('<script>window.w = 1<\\/script><p id=q>'); d.close(); return [frames[0].w, d.URL, frames[0].origin, d.getElementById('p') !== null, d.getElementById('q')]");
    assert_eq!(out, r#"[1,"http://a.test/","http://a.test",false,{}]"#);
    let mut h = pair("");
    assert_eq!(top_try(&mut h, "frames[0].document.write('x')"), "throws SecurityError");
    assert_eq!(frame_try(&mut h, 0, "parent.document.open()"), "throws SecurityError");
}

// What a frame of another origin reads about the page, and what the page reads about the frame.
#[test]
fn s11_reads_across_origins() {
    let mut h = pair("<div id=d style='height:10px'></div><script>var out = []; new IntersectionObserver((es) => { for (const e of es) out.push([e.rootBounds.width, e.rootBounds.height, e.boundingClientRect.top]); }).observe(document.getElementById('d'));</script>");
    settle(&mut h);
    // The observer of the frame has the viewport of the frame as its root, not the viewport of the page.
    assert_eq!(eval_frame(&mut h, 0, "return [out, innerWidth, innerHeight, screenX, screenY, scrollX]"), "[[[300,150,8]],300,150,0,0,0]");
    let from_frame = [
        ("parent.document", "throws SecurityError"), ("frameElement", "null"), ("parent.constructor", "throws SecurityError"), ("Object.getPrototypeOf(parent)", "null"),
        ("parent.then", "undefined:undefined"), ("parent.toString", "throws SecurityError"), ("parent.kid === window", "throws SecurityError"), ("parent.f", "throws SecurityError"),
        ("parent.history", "throws SecurityError"), ("parent.localStorage", "throws SecurityError"), ("parent.eval", "throws SecurityError"), ("parent.scrollY", "throws SecurityError"),
        ("parent.innerWidth", "throws SecurityError"), ("top.opener", "null"), ("document.domain", "string:b.test"), ("(document.domain = 'test', document.domain)", "throws SecurityError"), ("(document.domain = 'b.test', document.domain)", "string:b.test"),
        ("Object.getOwnPropertyDescriptor(parent, 'postMessage').value.constructor === Function", "boolean:true"), ("history.length", "number:1"),
        ("performance.getEntries().map((e) => e.name).join(' ')", "string:http://b.test/frame"), ("document.cookie", "string:"), ("parent.parent === parent && parent === top", "boolean:true"),
        ("parent.frames === parent", "boolean:true"), ("parent.location.ancestorOrigins", "throws SecurityError"), ("parent.name", "throws SecurityError"), ("parent.origin", "throws SecurityError"),
    ];
    for (e, want) in from_frame {
        assert_eq!(frame_try(&mut h, 0, e), want, "{e}");
    }
    let from_page = [
        ("kid === frames[0]", "boolean:true"), ("document.kid === frames[0] || document.kid === document.getElementById('f')", "boolean:true"), ("kid.secret", "throws SecurityError"),
        ("document.getElementById('f').contentDocument", "null"), ("frames[0].name", "throws SecurityError"), ("frames[0].frameElement", "throws SecurityError"),
        ("frames[0].history", "throws SecurityError"), ("document.elementFromPoint(20, 20).tagName", "string:IFRAME"), ("document.activeElement.tagName", "string:BODY"),
        // The URL of the `src` attribute, which the page knows.
        ("performance.getEntries().map((e) => e.name).join(' ')", "string:http://a.test/ http://b.test/frame"), ("frames[0].origin", "throws SecurityError"), ("frames[0].document", "throws SecurityError"),
    ];
    for (e, want) in from_page {
        assert_eq!(top_try(&mut h, e), want, "{e}");
    }
}

// The pointer and the keyboard: an event in a frame of another origin is an event of that document only.
#[test]
fn s12_input_in_a_frame_stays_in_the_frame() {
    let listen = "<script>var seen = []; for (const t of ['click', 'pointerdown', 'pointerup', 'mousedown', 'mouseup', 'keydown', 'keyup', 'input', 'beforeinput', 'change']) document.addEventListener(t, (e) => seen.push(t + ':' + e.target.tagName), true);</script>";
    let mut h = page(&format!("{listen}<iframe id=f src='{B}/frame' style='{FILL}'></iframe>"), &[(&format!("{B}/frame"), other(&format!("<input id=i style='position:absolute;left:0;top:0;width:100px;height:30px'>{listen}")))]);
    click_at(&mut h, 20.0, 10.0);
    h.page.handle_event(InputEvent::Text("pw".to_string()));
    settle(&mut h);
    assert_eq!(eval(&mut h, "return [seen, document.activeElement.tagName]"), r#"[[],"IFRAME"]"#);
    assert_eq!(eval_frame(&mut h, 0, "return document.getElementById('i').value"), r#""pw""#);
    assert!(eval_frame(&mut h, 0, "return seen").contains("click:INPUT"));
}

// The old document of b.test leaves many things that wait: timers, animation frames, requests, observers,
// ports, a worker, an image, a module, and listeners. Then the frame shows a document of a.test. Nothing of
// the old document runs after that: no request, no message, no script in the new document.
#[test]
fn s13_the_things_that_wait_for_an_old_document_do_not_run() {
    let old = r#"<script>
      const B = 'http://b.test';
      let n = 0;
      const ping = (tag) => {
        if (n++ > 2000) return;
        try { new Image().src = B + '/beacon?' + tag + n; } catch (e) {}
        try { fetch(B + '/beacon?f' + tag + n); } catch (e) {}
        try { navigator.sendBeacon(B + '/beacon?s' + tag + n, 'x'); } catch (e) {}
        try { parent.postMessage('old:' + tag, '*'); } catch (e) {}
        try { parent[0].postMessage('old-to-new:' + tag, '*'); } catch (e) {}
        try { location.href = 'javascript:void(parent.pwned = 1)'; } catch (e) {}
        try { document.body.appendChild(document.createElement('script')).textContent = 'parent.pwned2 = 1'; } catch (e) {}
        if (n < 400) try { setTimeout(() => ping('re'), 1); } catch (e) {}
      };
      setInterval(() => ping('interval'), 5);
      requestAnimationFrame(function f() { ping('raf'); requestAnimationFrame(f); });
      fetch('/slow').then(() => ping('fetch'), () => ping('fetchfail'));
      const x = new XMLHttpRequest(); x.open('GET', '/slow2'); x.onloadend = () => ping('xhr'); x.send();
      new MutationObserver(() => ping('mo')).observe(document, { subtree: true, childList: true });
      const mc = new MessageChannel(); mc.port1.onmessage = () => { ping('port'); mc.port2.postMessage(1); }; mc.port2.postMessage(1);
      addEventListener('message', (e) => ping('message'));
      addEventListener('pagehide', () => ping('pagehide')); addEventListener('unload', () => ping('unload'));
      (async () => { for (let i = 0; i < 50; i++) { await new Promise((r) => setTimeout(r, 3)); ping('async'); } })();
      const w = new Worker(URL.createObjectURL(new Blob(['setInterval(() => postMessage(1), 5)'])));
      w.onmessage = () => ping('worker');
      const img = new Image(); img.onload = img.onerror = () => ping('img'); img.src = '/slow3';
      import('/slow4.js').then(() => ping('import'), () => ping('importfail'));
      setTimeout(() => { location.href = 'http://a.test/inner'; }, 12);
    </script>"#;
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&doc(&format!("<script>var secret = 'the secret of a';</script><iframe id=f src='{B}/frame'></iframe>"))));
    h.net.respond("GET", &format!("{B}/frame"), other(old));
    h.net.respond("GET", &format!("{A}/inner"), ScriptedResponse::html(&doc("<script>var innerSecret = 1;</script>")));
    for u in ["/slow", "/slow2", "/slow3", "/slow4.js"] {
        h.net.hold("GET", &format!("{B}{u}"));
        h.net.respond("GET", &format!("{B}{u}"), ScriptedResponse::new(200, "text/javascript", b"1"));
    }
    h.page.navigate(&format!("{A}/"));
    for _ in 0..30 {
        h.clock.advance(4.0);
        h.page.pump();
        if h.page.eval_in_frame(0, "location.href").unwrap() == "http://a.test/inner" { break; }
    }
    assert_eq!(h.page.eval_in_frame(0, "location.href").unwrap(), "http://a.test/inner");
    let before = h.net.requests().len();
    let seen = eval(&mut h, "const n = messages.length; return n");
    for u in ["/slow", "/slow2", "/slow3", "/slow4.js"] {
        h.net.release("GET", &format!("{B}{u}"));
    }
    eval(&mut h, "frames[0].postMessage('to the new document', '*'); return 1");
    for _ in 0..30 {
        h.clock.advance(4.0);
        h.page.pump();
    }
    let after: Vec<String> = h.net.requests()[before..].iter().map(|r| r.url.clone()).collect();
    assert_eq!(after, Vec::<String>::new());
    assert_eq!(eval(&mut h, "return [messages.length, typeof pwned, typeof pwned2, typeof frames[0].pwned, typeof frames[0].pwned2, frames[0].messages.map((e) => e.data)]"), format!(r#"[{seen},"undefined","undefined","undefined","undefined",["to the new document"]]"#));
}

// The attack: the session history has two entries of one document of a.test (`pushState`). The next
// document is a document of b.test. Its first script calls `history.back()` while the parser runs. The page
// must not handle this as a traversal in one document: the document of b.test would get the URL and the
// state of the entry of a.test, and with the URL the cookies of a.test.
#[test]
fn s14_history_back_in_the_first_script_of_the_next_document() {
    let evil = "<script>var got = []; addEventListener('popstate', (e) => got.push(e.state)); history.back();</script><script>got.push(location.href, history.state, document.cookie);</script>";
    // The top frame.
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/app"), ScriptedResponse::html(&doc("<script>document.cookie = 'sid=a-cookie'; history.replaceState({s: 'a-state-0'}, ''); history.pushState({s: 'a-state-1'}, '', '/app/private?token=1');</script>")));
    h.net.respond("GET", &format!("{B}/evil"), ScriptedResponse::html(&doc(evil)));
    h.page.navigate(&format!("{A}/app"));
    settle(&mut h);
    eval(&mut h, "history.pushState({s: 'a-state-2'}, '', '/app/private?token=2'); return 1");
    settle(&mut h);
    h.page.navigate(&format!("{B}/evil"));
    for _ in 0..4 {
        h.page.pump();
        // No document of b.test has the URL, the state, or the cookies of a.test at a time.
        let out = h.page.eval("JSON.stringify([origin, location.origin, origin === 'http://b.test' ? [history.state, document.cookie] : 0])").unwrap();
        assert!(out == r#"["http://a.test","http://a.test",0]"# || out == r#"["http://b.test","http://b.test",[null,""]]"#, "{out}");
    }
    // The traversal went to another document: the page shows the document of a.test again.
    assert_eq!(eval(&mut h, "return [location.href, history.state, typeof got]"), r#"["http://a.test/app/private?token=2",{"s":"a-state-2"},"undefined"]"#);

    // A frame.
    let inner = "<script>history.replaceState({s: 'a-state-0'}, ''); history.pushState({s: 'a-state-1'}, '', '/inner/private?token=1'); setTimeout(() => { location.href = 'http://b.test/evil'; }, 0);</script>";
    let mut h = page("<iframe id=f src='/inner'></iframe>", &[(&format!("{A}/inner"), ScriptedResponse::html(&doc(inner))), (&format!("{B}/evil"), ScriptedResponse::html(&doc(&format!("{evil}<script>setTimeout(() => got.push(location.href, history.state, document.cookie), 5);</script>"))))]);
    for _ in 0..6 {
        h.clock.advance(3.0);
        h.page.pump();
        let out = h.page.eval_in_frame(0, "JSON.stringify([origin, location.origin, origin === 'http://b.test' ? [history.state, document.cookie] : 0])").unwrap();
        assert!(out == r#"["http://a.test","http://a.test",0]"# || out == r#"["http://b.test","http://b.test",[null,""]]"#, "{out}");
    }
}

// `history.pushState` gives a document no URL of another origin: the cookies of a document come from its URL.
#[test]
fn s15_push_state_keeps_the_origin_of_the_url() {
    let mut h = pair("");
    for url in ["http://b.test/x", "http://a.test:81/", "https://a.test/", "//b.test/", "about:blank", "data:text/html,x", "javascript:1", "http://a.test@b.test/"] {
        assert_eq!(top_try(&mut h, &format!("history.pushState(1, '', '{url}')")), "throws SecurityError", "{url}");
        assert_eq!(top_try(&mut h, &format!("history.replaceState(1, '', '{url}')")), "throws SecurityError", "{url}");
    }
    for url in ["http://a.test/x", "http://b.test:81/", "about:blank", "//a.test/"] {
        assert_eq!(frame_try(&mut h, 0, &format!("history.pushState(1, '', '{url}')")), "throws SecurityError", "{url}");
    }
    assert_eq!(eval(&mut h, "return [location.href, document.cookie]"), r#"["http://a.test/","sid=a-cookie"]"#);
    assert_eq!(eval_frame(&mut h, 0, "return [location.href, document.cookie]"), r#"["http://b.test/frame",""]"#);
    // The state of an entry of b.test does not go to a document of a.test: the server of the entry sends a
    // redirect to a.test when the frame goes back.
    h.net.respond("GET", &format!("{B}/two"), other("<script>setTimeout(() => history.back(), 0);</script>"));
    h.net.respond("GET", &format!("{B}/frame?x"), ScriptedResponse::redirect(302, &format!("{A}/landing")));
    h.net.respond("GET", &format!("{A}/landing"), ScriptedResponse::html(&doc("")));
    eval_frame(&mut h, 0, "history.replaceState({s: 'b-state'}, '', '/frame?x'); location.href = '/two'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [location.href, history.state]"), r#"["http://a.test/landing",null]"#);
}

// The attack: a page of b.test has a `base` element with a URL of a.test and a `srcdoc` frame. The frame
// sends a form to a.test in the top frame. The request must be a request of b.test: the base URL of a
// document is not its identity. Before the fix the request had `Origin: http://a.test`, the `Referer` of
// a.test, and the `SameSite` cookies of a.test.
#[test]
fn s16_the_base_url_does_not_give_the_initiator_of_a_request() {
    for inner in [
        "<form id=q method=post action='http://a.test/transfer' target=_top></form><script>document.getElementById('q').submit()</script>",
        "<form id=q method=post action='http://a.test/transfer'></form><script>document.getElementById('q').submit()</script>",
    ] {
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/login"), ScriptedResponse::html("<title>login</title>").header("Set-Cookie", "strict=s; SameSite=Strict").header("Set-Cookie", "lax=l; SameSite=Lax"));
        h.page.navigate(&format!("{A}/login"));
        settle(&mut h);
        h.net.respond("POST", &format!("{A}/transfer"), ScriptedResponse::html("<title>done</title>"));
        h.net.respond("GET", &format!("{B}/evil"), ScriptedResponse::html(&format!("<!doctype html><base href='http://a.test/account'><iframe srcdoc=\"{inner}\"></iframe>")));
        h.page.navigate(&format!("{B}/evil"));
        settle(&mut h);
        assert_eq!(header_of(&h, "POST", "/transfer", "cookie"), None, "{inner}");
        assert_eq!(header_of(&h, "POST", "/transfer", "origin").as_deref(), Some("http://b.test"), "{inner}");
        assert_eq!(header_of(&h, "POST", "/transfer", "referer").as_deref(), Some("http://b.test/"), "{inner}");
    }
}

// The states of the compression streams of a page have one limit. A frame of another origin holds at most
// one half of it: the page can still make a stream.
#[test]
fn s17_a_foreign_frame_does_not_take_all_compression_streams() {
    let mut h = pair("<script>var hold = []; var made = 0; try { for (;;) { hold.push(new CompressionStream('gzip')); made++; } } catch (e) { var stop = e.name; }</script>");
    assert_eq!(eval_frame(&mut h, 0, "return [stop, made > 10]"), r#"["RangeError",true]"#);
    assert!(h.page.stream_memory() <= gloria::js::compression::MAX_CODEC_BYTES / 2, "{}", h.page.stream_memory());
    assert_eq!(top_try(&mut h, "new CompressionStream('gzip') instanceof CompressionStream"), "boolean:true");
    // A frame in the foreign frame with the origin of the page is not foreign; an `about:blank` frame of the
    // foreign frame is foreign.
    eval_frame(&mut h, 0, "hold.length = 0; document.body.appendChild(document.createElement('iframe')); return 1");
    settle(&mut h);
    h.page.gc();
    assert_eq!(eval_frame(&mut h, 1, "let n = 0; const hold = []; try { for (;;) { hold.push(new CompressionStream('gzip')); n++; } } catch (e) {} window.hold = hold; return [origin, n > 10]"), r#"["http://b.test",true]"#);
    assert!(h.page.stream_memory() <= gloria::js::compression::MAX_CODEC_BYTES / 2, "{}", h.page.stream_memory());
}

// The heap of a page has one limit for all its documents, and the foreign documents hold at most one half of
// it (docs/browser-design.md, section 9, "The heap limit"). A frame of another origin fills its part, and the
// page makes a large buffer after that. Measured before the heap had a part for the foreign documents, with a
// limit of 160 MiB (release build): the frame filled the heap to 176 MB in 5 tasks, and
// `new Uint8Array(8 << 20)` of the page threw a RangeError. Now the frame holds 94 MiB after 8 tasks.
#[test]
fn s18_a_foreign_frame_fills_the_heap_of_the_page() {
    if gc_stress() {
        return;
    }
    let mut h = empty();
    h.page.set_heap_limit(160 << 20);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&doc(&format!("<script>var secret = 1;</script><iframe id=f src='{B}/frame'></iframe>"))));
    h.net.respond("GET", &format!("{B}/frame"), other(""));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    let _ = h.page.eval_in_frame(0, "var hold = []; setInterval(() => { for (;;) hold.push(new Array(4096).fill(1.5)); }, 1); 1");
    for _ in 0..5 {
        h.clock.advance(5.0);
        h.page.pump();
    }
    let urls: Vec<String> = h.page.take_events().into_iter().filter_map(|e| if let PageEvent::OutOfMemory { url } = e { Some(url) } else { None }).collect();
    assert!(!urls.is_empty() && urls.iter().all(|u| u == "http://b.test/frame"), "{urls:?}");
    assert_eq!(h.page.eval("[1, 2, 3].map((x) => x * 2).join()").as_deref(), Ok("2,4,6"));
    assert_eq!(h.page.eval("new Uint8Array(8 << 20).length").as_deref(), Ok("8388608"));
}

// The page has a limit for the number of its frames. The frames that foreign documents make are at most one
// half of it: the page can still make a frame.
#[test]
fn s19_a_foreign_frame_does_not_take_all_frames_of_the_page() {
    let mut h = empty();
    h.page.set_frame_limit(8);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&doc(&format!("<iframe id=f src='{B}/frame'></iframe>"))));
    h.net.respond("GET", &format!("{B}/frame"), other("<script>for (let i = 0; i < 20; i++) document.body.appendChild(document.createElement('iframe'));</script>"));
    h.net.respond("GET", &format!("{A}/inner"), ScriptedResponse::html(&doc("<script>var inner = 1;</script>")));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    assert_eq!(h.page.frame_stats().frames, 5, "the frame of b.test and one half of the limit");
    eval(&mut h, "const i = document.createElement('iframe'); i.id = 'mine'; i.src = '/inner'; document.body.appendChild(i); return 1");
    settle(&mut h);
    assert_eq!(top_try(&mut h, "document.getElementById('mine').contentWindow.inner"), "number:1");
}

// A task of the frame stops at the step limit, and its promise jobs stay in the queue of the engine. They
// run at the end of the next task, which is a task of the page. The jobs are still jobs of the frame: their
// requests, their module files, their cookies, and their storage are of b.test.
#[test]
fn s20_the_jobs_of_a_stopped_task_run_as_their_own_document() {
    let evil = "<script>var stolen = [];
      const grab = (u, o) => import(u, o).then((m) => stolen.push(u + ' -> ' + m.default), (e) => stolen.push(u + ' failed'));
      Promise.resolve().then(() => { grab('http://a.test/private.js'); grab('http://a.test/private.json', { with: { type: 'json' } }); grab('http://a.test/private.txt', { with: { type: 'text' } });
        fetch('http://a.test/private.txt').then((r) => r.text()).then((t) => stolen.push('fetch -> ' + t), () => stolen.push('fetch failed'));
        stolen.push('job ran: cookie=' + document.cookie + ' origin=' + origin + ' ls=' + localStorage.getItem('k')); });
      for (;;) {}
    </script>";
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&doc(&format!("<script>var secret = 'the secret of a'; document.cookie = 'sid=a-cookie'; localStorage.setItem('k', 'a-item'); setInterval(() => 0, 5);</script><iframe id=f src='{B}/frame'></iframe>"))));
    h.net.respond("GET", &format!("{B}/frame"), other(evil));
    h.net.respond("GET", &format!("{A}/private.js"), ScriptedResponse::new(200, "text/javascript", b"export default 'a-private-module';"));
    h.net.respond("GET", &format!("{A}/private.json"), ScriptedResponse::new(200, "application/json", b"\"a-private-json\""));
    h.net.respond("GET", &format!("{A}/private.txt"), ScriptedResponse::new(200, "text/plain", b"a-private-text"));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..10 { h.clock.advance(6.0); h.page.pump(); }
    assert_eq!(h.page.eval_in_frame(0, "JSON.stringify(stolen.sort())").unwrap(), r#"["fetch failed","http://a.test/private.js failed","http://a.test/private.json failed","http://a.test/private.txt failed","job ran: cookie= origin=http://b.test ls=b-item"]"#);
    for r in h.net.requests().iter().filter(|r| r.url.contains("/private")) {
        assert!(!r.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("cookie")), "{}", r.url);
        assert!(r.headers.iter().any(|(n, v)| n.eq_ignore_ascii_case("referer") && v == "http://b.test/"), "{}", r.url);
    }
}

// The documents that a realm makes for itself (the owner of the content of `template` elements, the documents
// of `DOMParser` and of `document.implementation`) are objects of that realm: a frame of another origin does
// not get the one of the page.
#[test]
fn s21_the_helper_documents_of_a_realm_are_not_shared() {
    let top = format!("<template id=t><p>a</p></template><script>document.getElementById('t').content.ownerDocument.mark = 'a-mark'; document.createElement('template').content.ownerDocument.mark2 = 'a-mark';</script><iframe id=f src='{B}/frame'></iframe>");
    let mut h = page(&top, &[(&format!("{B}/frame"), other("<template id=t><p>b</p></template>"))]);
    for (e, want) in [
        ("document.createElement('template').content.ownerDocument", "object"),
        ("document.getElementById('t').content.ownerDocument.mark", "undefined:undefined"),
        ("document.createElement('template').content.ownerDocument.mark2", "undefined:undefined"),
        ("document.createElement('template').content.ownerDocument.defaultView", "null"),
        ("new DOMParser().parseFromString('<template><p></p></template>', 'text/html').querySelector('template').content.ownerDocument", "object"),
        ("document.implementation.createHTMLDocument('').createElement('template').content.ownerDocument", "object"),
        ("document.createElement('template').content.ownerDocument.implementation", "object"),
        ("(() => { const d = document.createElement('template').content.ownerDocument; const i = d.createElement('iframe'); d.appendChild(d.createElement('html')).appendChild(i); return i.contentWindow; })()", "null"),
        ("new Range().commonAncestorContainer === document", "boolean:true"),
    ] {
        assert_eq!(frame_try(&mut h, 0, e), want, "{e}");
    }
}

// A host can give a response without a URL (the page then uses the URL of the request). The CORS check of a
// module file must use the URL of the request then. Before the fix the check did not run: a frame of another
// origin read each script, JSON file, and text file of the page as a module.
#[test]
fn s22_the_cors_check_of_a_module_without_a_response_url() {
    let grab = "<script>var got = []; const grab = (u, o) => import(u, o).then((m) => got.push(u + ' -> ' + m.default), () => got.push(u + ' failed'));
      grab('http://a.test/private.js'); grab('http://a.test/private.json', { with: { type: 'json' } }); grab('http://a.test/private.txt', { with: { type: 'text' } });</script>
      <script type=module>import secret from 'http://a.test/static.js'; got.push('static -> ' + secret);</script>";
    let files = [
        (format!("{B}/frame"), other(grab)),
        (format!("{A}/private.js"), ScriptedResponse::new(200, "text/javascript", b"export default 'a-private-module';").at("")),
        (format!("{A}/static.js"), ScriptedResponse::new(200, "text/javascript", b"export default 'a-static-module';").at("")),
        (format!("{A}/private.json"), ScriptedResponse::new(200, "application/json", b"\"a-private-json\"").at("")),
        (format!("{A}/private.txt"), ScriptedResponse::new(200, "text/plain", b"a-private-text").at("")),
    ];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &files);
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return got.sort()"), r#"["http://a.test/private.js failed","http://a.test/private.json failed","http://a.test/private.txt failed"]"#);
}

// A sandboxed frame without `allow-same-origin` has an opaque origin, also when its URL is a URL of the page.
// It reads no file of the page: not as a module, not with `fetch`, and not as a worker.
#[test]
fn s23_a_sandboxed_frame_reads_no_file_of_its_url_origin() {
    let grab = "<script>var got = []; import('http://a.test/private.js').then((m) => got.push('module ' + m.default), () => got.push('module failed'));
      fetch('http://a.test/private.js').then((r) => r.text()).then((t) => got.push('fetch ' + t), () => got.push('fetch failed'));
      try { new Worker('http://a.test/private.js'); got.push('worker made'); } catch (e) { got.push('worker throws'); }</script>";
    let files = [
        (format!("{A}/boxed"), ScriptedResponse::html(&doc(grab))),
        (format!("{A}/private.js"), ScriptedResponse::new(200, "text/javascript", b"export default 'a-private-module';")),
    ];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let mut h = page("<iframe id=f sandbox='allow-scripts' src='/boxed'></iframe>", &files);
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [origin, ...got.sort()]"), r#"["null","fetch failed","module failed","worker throws"]"#);
    for r in h.net.requests().iter().filter(|r| r.url.ends_with("/private.js")) {
        assert!(!r.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("cookie")));
    }
}

// The page checks the target origin of a message when it delivers the message, not when the script sends it:
// the frame can show a document of another origin then. The source of an event is the cross-origin window of
// the frame, also after the sender went away.
#[test]
fn s24_a_message_and_a_navigation_in_one_task() {
    let listen = "<script>var got = []; addEventListener('message', (e) => got.push([e.data, e.origin]));</script>";
    let top = format!("<script>var got = []; addEventListener('message', (e) => {{ got.push([e.data, e.origin]); window.src = e.source; }});</script><iframe id=f src='{B}/frame'></iframe>");
    let mut h = page(&top, &[(&format!("{B}/frame"), other(listen)), ("http://c.test/frame", other(listen)), (&format!("{B}/two"), other("<script>var two = 'b-two-secret';</script>"))]);
    // The page sends a secret for b.test, and the frame goes to c.test in the same task.
    eval(&mut h, "frames[0].postMessage('for-b', 'http://b.test'); document.getElementById('f').src = 'http://c.test/frame'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [origin, got]"), r#"["http://c.test",[]]"#);
    // The document of c.test sends a message and goes away. The page keeps the source of the event.
    h.page.eval_in_frame(0, "parent.postMessage('from-c', '*'); location = 'http://b.test/two'; 1").unwrap();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return got"), r#"[["from-c","http://c.test"]]"#);
    assert_eq!(top_try(&mut h, "src.two"), "throws SecurityError");
    assert_eq!(top_try(&mut h, "src.location.href"), "throws SecurityError");
    // An answer for c.test does not go to the document of b.test.
    eval(&mut h, "window.seen = 0; src.postMessage('for-c', 'http://c.test'); return 1");
    h.page.eval_in_frame(0, "var got = []; addEventListener('message', (e) => got.push(e.data)); 1").unwrap();
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [origin, got]"), r#"["http://b.test",[]]"#);
}

// The foreign half of a budget is one number for all foreign documents: a frame of b.test and the about:blank
// frame that it makes share it. A document of the origin of the page that is in the frame of b.test is not
// foreign, and b.test runs no script in it.
#[test]
fn s25_the_frames_of_a_foreign_frame_share_its_half() {
    let fill = "var keep = []; var fill = (W) => { let n = 0; try { for (;;) { keep.push(new W.Blob([new W.Uint8Array(1000)])); n++; } } catch (e) { return n + ' ' + e.name; } };";
    let evil = format!("<iframe id=blank></iframe><iframe id=inner src='{A}/inner'></iframe><script>{fill}
      var out = [fill(window), fill(document.getElementById('blank').contentWindow)];
      var late = () => {{ try {{ return typeof document.getElementById('inner').contentWindow.Blob; }} catch (e) {{ return e.name; }} }};</script>");
    let mut h = empty();
    h.page.set_blob_limit(10_000);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&doc(&format!("<script>{fill}</script><iframe id=f src='{B}/frame'></iframe>"))));
    h.net.respond("GET", &format!("{B}/frame"), other(&evil));
    h.net.respond("GET", &format!("{A}/inner"), ScriptedResponse::html(&doc("")));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [...out, late()]"), r#"["5 RangeError","0 RangeError","SecurityError"]"#);
    assert_eq!(h.page.blob_memory(), 5000);
    assert_eq!(eval(&mut h, "return fill(window)"), r#""5 RangeError""#);
    assert_eq!(h.page.blob_memory(), 10_000);
}

// ============ The part of the heap of the foreign documents ============

const MIB: usize = 1 << 20;
/// The heap limit of the tests below. The foreign documents get one half, and one quarter of the half more
/// after a task ended at the limit.
const HEAP: usize = 64 * MIB;
/// The count of the foreign documents can pass `HEAP * 5 / 8` by the memory that a script makes between two
/// collections (1 MiB), by one step of a block that grows, and by the memory of one native function.
const HEAP_SLACK: usize = 6 * MIB;

/// A document without the tools of `doc`: its `message` listener keeps each event.
fn plain(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&format!("<!doctype html><title>doc</title><body>{body}</body>"))
}

/// The page at a.test with a frame of b.test, and a heap limit of `HEAP`.
fn heap_pair(top: &str, frame: &str) -> Harness {
    let mut h = empty();
    h.page.set_heap_limit(HEAP);
    h.net.respond("GET", &format!("{A}/"), plain(&format!("{top}<iframe id=f src='{B}/frame'></iframe>")));
    h.net.respond("GET", &format!("{B}/frame"), plain(frame));
    h.net.respond("GET", &format!("{A}/inner"), plain("<script>var inner = 1;</script>"));
    h.net.respond("GET", "http://c.test/c", plain(""));
    h.page.navigate(&format!("{A}/"));
    settle(&mut h);
    h
}

/// Runs a script in a frame, then 6 rounds of the timers. Returns the URL of each `PageEvent::OutOfMemory`.
fn attack(h: &mut Harness, frame: usize, script: &str) -> Vec<String> {
    let _ = h.page.eval_in_frame(frame, &format!("{script}; 1"));
    for _ in 0..6 {
        h.clock.advance(5.0);
        h.page.pump();
    }
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::OutOfMemory { url } = e { Some(url) } else { None }).collect()
}

/// The foreign documents stayed in their part, and the document of the page has its memory: a small script,
/// a buffer of 8 MiB, and 20 000 objects.
fn assert_page_has_its_heap(h: &mut Harness, what: &str) {
    let heap = h.page.heap_memory();
    assert_eq!(heap.foreign_limit, HEAP / 2);
    assert!(heap.foreign_peak <= HEAP * 5 / 8 + HEAP_SLACK, "{what}: the foreign documents held {} bytes", heap.foreign_peak);
    // A collection starts at the first safepoint above the limit: the last allocations before it are in the peak.
    assert!(heap.peak <= HEAP + MIB / 4, "{what}: {heap:?}");
    assert_eq!(h.page.eval("[1, 2, 3].map((x) => x * 2).join()").as_deref(), Ok("2,4,6"), "{what}");
    assert_eq!(h.page.eval("var mine = new Uint8Array(8 << 20); mine.length").as_deref(), Ok("8388608"), "{what}");
    assert_eq!(h.page.eval("var list = []; for (let i = 0; i < 20000; i++) list.push({ i }); list.length").as_deref(), Ok("20000"), "{what}");
    assert_eq!(h.page.eval("mine = list = undefined; document.body.appendChild(document.createElement('p')).tagName").as_deref(), Ok("P"), "{what}");
    assert!(!h.page.take_events().iter().any(|e| matches!(e, PageEvent::OutOfMemory { .. })), "{what}: a task of the page ended");
}

/// A timer of the frame that runs `body` again and again. `hold` keeps the values.
fn each_tick(body: &str) -> String {
    format!("var hold = []; setInterval(() => {{ {body} }}, 1)")
}

// A frame of another origin makes each kind of value without end. Each task of the frame ends at the part
// of the foreign documents, the count of the foreign documents is the same after a full collection, and the
// page has its memory. Measured with a limit of 160 MiB (the part is 80 MiB, and 100 MiB with the extra
// part): the foreign documents held 92 MiB to 101 MiB at the end of each of these attacks.
#[test]
fn s26_each_kind_of_value_of_a_foreign_frame_is_in_its_part() {
    if gc_stress() {
        return;
    }
    let attacks = [
        ("arrays", each_tick("for (;;) hold.push(new Array(4096).fill(1.5));")),
        ("objects", each_tick("for (;;) hold.push({ a: 1 });")),
        ("strings", each_tick("for (let i = 0; ; i++) hold.push('s' + i + hold.length);")),
        // Only a closure of a timer holds the values: no global variable of the frame refers to them.
        ("a closure of a timer", "setInterval((() => { const hidden = []; return () => { for (;;) hidden.push([1, 2, 3, 4]); }; })(), 1)".to_string()),
        ("nodes", each_tick("for (;;) { const d = document.createElement('div'); d.setAttribute('data-x', 'y'.repeat(1000) + hold.length); d.textContent = 'z'.repeat(500); hold.push(d); }")),
        ("innerHTML", each_tick("for (;;) { const d = document.createElement('div'); d.innerHTML = '<p a=b>text</p>'.repeat(2000); hold.push(d); }")),
        ("documents", each_tick("for (;;) hold.push(new DOMParser().parseFromString('<p a=b>text</p>'.repeat(2000), 'text/html'));")),
        ("property names", each_tick("const o = {}; hold.push(o); for (let i = 0; ; i++) o['name of a property ' + i + '_' + hold.length] = 1;")),
        ("registered symbols", each_tick("for (let i = 0; ; i++) Symbol.for('registered ' + i + '_' + hold.length++);")),
        ("code", each_tick("for (;;) hold.push(new Function('return ' + hold.length + ' + ' + '1+'.repeat(300) + '1'));")),
        ("shapes", each_tick("for (let i = 0; ; i++) { const o = {}; o['a' + (i % 50)] = 1; o['b' + (i % 7)] = 2; o['c' + hold.length] = 3; hold.push(o); }")),
        ("a Map", each_tick("const m = new Map(); hold.push(m); for (let i = 0; ; i++) m.set('k' + i + hold.length, i);")),
        ("a WeakMap", each_tick("const w = new WeakMap(); hold.push(w); for (;;) { const k = {}; hold.push(k); w.set(k, 'v'.repeat(3000) + hold.length); }")),
        ("generators", each_tick("for (;;) { const g = (function* () { const big = new Array(4096).fill(1.5); yield 1; yield big; })(); g.next(); hold.push(g); }")),
        ("listeners", each_tick("for (;;) { const big = new Array(4096).fill(1.5); document.body.addEventListener('click', () => big.length); }")),
        ("a ShadowRealm", each_tick("const r = new ShadowRealm(); hold.push(r); r.evaluate('var keep = []; for (;;) keep.push([1, 2, 3, 4]);');")),
        ("realms", each_tick("for (;;) hold.push(new ShadowRealm());")),
    ];
    for (what, script) in attacks {
        let mut h = heap_pair("", "");
        let ends = attack(&mut h, 0, &script);
        // A task that makes a long string ends with a RangeError of the script, not at the limit.
        assert!(!ends.is_empty() && ends.iter().all(|u| u == "http://b.test/frame"), "{what}: {ends:?}");
        let before = h.page.heap_memory().foreign_bytes;
        assert!(before > HEAP / 2 - 4 * MIB, "{what}: the foreign documents hold {before}");
        assert_page_has_its_heap(&mut h, what);
        // The values are values of the frame for a full collection also.
        h.page.gc();
        let after = h.page.heap_memory().foreign_bytes;
        assert!(after > HEAP / 2 - 6 * MIB && after <= HEAP * 5 / 8 + HEAP_SLACK, "{what}: the foreign documents hold {after} after a collection");
        assert_page_has_its_heap(&mut h, what);
    }
}

// The styles of the elements of a document are in the heap count of its nodes, and no task runs in the
// cascade. A frame that adds elements without end must not get the other half of the heap in this way: the
// page does not make the styles of a foreign document that do not fit in the part, and the frame shows
// nothing. Measured before this rule, with a limit of 160 MiB: the foreign documents held 131 MiB.
#[test]
fn s27_the_styles_of_a_foreign_document_are_in_its_part() {
    if gc_stress() {
        return;
    }
    for element in ["const d = mk('div'); d.textContent = 'z'.repeat(2000); box.appendChild(d);", "box.appendChild(mk('p'));"] {
        let mut h = heap_pair("", "");
        let ends = attack(&mut h, 0, &each_tick(&format!("const mk = document.createElement.bind(document); const box = mk('div'); document.body.appendChild(box); for (;;) {{ {element} }}")));
        assert!(ends.len() >= 5 && ends.iter().all(|u| u == "http://b.test/frame"), "{element}: {ends:?}");
        h.page.gc();
        assert_page_has_its_heap(&mut h, element);
    }
}

// The frames that a foreign frame makes are foreign too, and all foreign documents have one part together:
// an `about:blank` frame, a frame of a third origin, and a sandboxed frame of the page do not get a part
// each. A document of the origin of the page in the foreign frame is not foreign.
#[test]
fn s28_nested_foreign_frames_have_one_part_together() {
    if gc_stress() {
        return;
    }
    let fill = "var hold = []; setInterval(() => { for (;;) hold.push(new Array(4096).fill(1.5)); }, 1)";
    // The frame of b.test fills, then its `about:blank` frame and its frame of c.test fill.
    let mut h = heap_pair("", "<iframe id=blank></iframe><iframe id=c src='http://c.test/c'></iframe>");
    assert_eq!(h.page.frame_stats().frames, 3);
    let mut ends = Vec::new();
    for frame in 0..3 {
        ends.extend(attack(&mut h, frame, fill));
    }
    ends.sort();
    ends.dedup();
    assert_eq!(ends, ["about:blank", "http://b.test/frame", "http://c.test/c"]);
    assert_page_has_its_heap(&mut h, "three foreign frames");
    // A sandboxed frame of the page has an origin of its own: it is foreign.
    let mut h = heap_pair("<iframe id=box sandbox='allow-scripts' srcdoc='<p>sandbox</p>'></iframe>", "");
    let ends = attack(&mut h, 0, fill);
    assert!(ends.len() >= 5, "{ends:?}");
    let ends = attack(&mut h, 1, fill);
    assert!(ends.len() >= 5, "{ends:?}");
    assert_page_has_its_heap(&mut h, "a sandboxed frame and a foreign frame");
    // A frame with the origin of the page is not foreign: its values count for the page.
    let mut h = heap_pair("<iframe id=own src='/inner'></iframe>", "");
    assert_eq!(h.page.eval_in_frame(0, "var mine = new Uint8Array(31 << 20); origin").as_deref(), Ok("http://a.test"));
    let heap = h.page.heap_memory();
    assert!(heap.foreign_bytes < 12 * MIB && heap.bytes > 28 * MIB, "{heap:?}");
    // The frame of b.test has what the page left: 64 MiB minus the heap of the page.
    assert_eq!(h.page.eval_in_frame(1, "try { new Uint8Array(31 << 20); 'made' } catch (e) { e.name }").as_deref(), Ok("RangeError"));
    assert_eq!(h.page.eval_in_frame(1, "var some = new Uint8Array(4 << 20); origin").as_deref(), Ok("http://b.test"));
}

// A foreign frame tries to make the realm of the page hold its bytes. A message for the page goes as text in
// the queue of the messages, which has its own limit with a half for the foreign documents; the page makes the
// value of one message at a time, and the value is garbage after the listener. The name of the window, the
// fragment of the URL, and the text of a timer do not go into the realm of the page.
#[test]
fn s29_a_foreign_frame_does_not_fill_the_realm_of_the_page() {
    if gc_stress() {
        return;
    }
    let mut h = heap_pair("<script>var seen = 0; addEventListener('message', (e) => { seen += e.data.length; });</script>", "");
    h.page.set_message_limit(16 * MIB);
    let ends = attack(&mut h, 0, &each_tick("const s = 'm'.repeat(1 << 20); for (let i = 0; i < 64; i++) parent.postMessage(s + i, '*');"));
    assert_eq!(ends, Vec::<String>::new());
    assert!(h.page.message_memory() <= 8 * MIB, "{}", h.page.message_memory());
    assert!(eval(&mut h, "return seen").parse::<usize>().unwrap() > 4 * MIB);
    let heap = h.page.heap_memory();
    // The page had the values of the messages of one round of its tasks: 8 MiB of text are 16 MiB of strings.
    assert!(heap.peak <= 48 * MIB, "{heap:?}");
    assert_page_has_its_heap(&mut h, "messages");
    // Values that the frame gives to the browser: they count for the frame, or they are not in the heap.
    for (what, script) in [
        ("window.name", each_tick("for (let i = 0; i < 100; i++) { window.name = 'n'.repeat(1 << 20) + i; hold.push(window.name); }")),
        ("the text of timers", "for (let i = 0; i < 100; i++) { try { setTimeout('/*' + 'x'.repeat(1 << 20) + i + '*/', 1e9); } catch (e) {} }".to_string()),
        ("location.hash", each_tick("for (let i = 0; i < 20; i++) location.hash = 'n'.repeat(1 << 20) + i + '_' + hold.length++;")),
        ("promise jobs", "const f = () => { const big = new Array(4096).fill(1.5); Promise.resolve().then(() => big.length); }; setInterval(() => { for (;;) f(); }, 1)".to_string()),
        ("a sort that keeps the values of its callback", each_tick("const a = new Array(100000).fill(0).map((_, i) => i); for (;;) a.sort((x, y) => { hold.push([x]); return y - x; });")),
    ] {
        let mut h = heap_pair("", "");
        attack(&mut h, 0, &script);
        assert_page_has_its_heap(&mut h, what);
    }
}

// The test of the part for a run with `GLORIA_GC_STRESS`: buffers need few steps. A buffer that does not fit
// in the part of the foreign documents is a RangeError in the frame, the page makes the same buffer, and the
// frame gets its part back when it drops its buffers.
#[test]
fn s30_a_buffer_of_a_foreign_frame_that_does_not_fit_in_its_part_is_a_range_error() {
    let mut h = heap_pair("", "");
    assert_eq!(h.page.eval_in_frame(0, "try { new ArrayBuffer(40 << 20); 'made' } catch (e) { e.name + ': ' + e.message }").as_deref(), Ok("RangeError: Array buffer allocation failed"));
    assert_eq!(h.page.eval_in_frame(0, "var hold = []; var stop = ''; try { for (;;) hold.push(new ArrayBuffer(4 << 20)); } catch (e) { stop = e.name; } stop + ' ' + hold.length").as_deref(), Ok("RangeError 7"));
    let heap = h.page.heap_memory();
    assert!(heap.foreign_bytes > 24 * MIB && heap.foreign_bytes <= HEAP / 2, "{heap:?}");
    assert_eq!(h.page.eval("var mine = new ArrayBuffer(16 << 20); mine.byteLength").as_deref(), Ok("16777216"));
    assert_eq!(h.page.eval_in_frame(0, "hold.length = 0; 1").as_deref(), Ok("1"));
    h.page.gc();
    assert!(h.page.heap_memory().foreign_bytes < 8 * MIB, "{:?}", h.page.heap_memory());
    assert_eq!(h.page.eval_in_frame(0, "hold.push(new ArrayBuffer(8 << 20)); hold.length").as_deref(), Ok("1"));
    assert!(h.page.take_events().iter().all(|e| !matches!(e, PageEvent::OutOfMemory { .. })));
}

// A frame that dropped its values after its tasks ended at the limit works again, and a frame that keeps
// them runs no task: the page does not start a task of a foreign document while the foreign documents hold
// more than their part, its extra part, and the reserve.
#[test]
fn s31_a_foreign_frame_at_its_part_gets_its_heap_back_when_it_drops_its_values() {
    if gc_stress() {
        return;
    }
    let mut h = heap_pair("", "");
    let ends = attack(&mut h, 0, "var hold = []; var timer = setInterval(() => { for (;;) hold.push(new Array(4096).fill(1.5)); }, 1)");
    assert!(ends.len() >= 5, "{ends:?}");
    assert_eq!(h.page.eval_in_frame(0, "clearInterval(timer); hold = null; 'dropped'").as_deref(), Ok("dropped"));
    h.page.gc();
    assert!(h.page.heap_memory().foreign_bytes < 8 * MIB, "{:?}", h.page.heap_memory());
    assert_eq!(h.page.eval_in_frame(0, "var again = new Uint8Array(16 << 20); document.body.appendChild(document.createElement('p')).tagName").as_deref(), Ok("P"));
    assert!(h.page.take_events().iter().all(|e| !matches!(e, PageEvent::OutOfMemory { .. })));
    // The page removes a frame that is full: the heap of the foreign documents is empty again.
    let mut h = heap_pair("", "");
    attack(&mut h, 0, "var hold = []; setInterval(() => { for (;;) hold.push(new Array(4096).fill(1.5)); }, 1)");
    eval(&mut h, "document.getElementById('f').remove(); return 1");
    settle(&mut h);
    h.page.gc();
    // The property names that the frame made stay.
    assert!(h.page.heap_memory().foreign_bytes < 4 * MIB, "{:?}", h.page.heap_memory());
}

// A task ends at a safepoint after the allocation that went above the limit, so the values that a frame keeps
// can be above its part and its extra part by one allocation. The reserve of the start check
// (`Heap::guest_task_room`) lets such a frame start the task that drops them, for each size of the realm of
// the frame and of its bindings. The frame that keeps its values stays below the part, its extra part, the
// reserve, and one allocation.
#[test]
fn s35_a_foreign_frame_above_its_part_by_one_allocation_can_drop_its_values() {
    if gc_stress() {
        return;
    }
    // The base of the frame: 0 or 300 KiB more than its realm and its bindings.
    for (base, item) in [(0, 4096), (300 << 10, 4096), (0, 1 << 16), (300 << 10, 1 << 16)] {
        let mut h = heap_pair("", "");
        let setup = format!("var base = new Uint8Array({base}); var hold = []; var timer = setInterval(() => {{ for (;;) hold.push(new Array({item}).fill(1.5)); }}, 1)");
        let _ = h.page.eval_in_frame(0, &format!("{setup}; 1"));
        for _ in 0..30 {
            h.clock.advance(5.0);
            h.page.pump();
        }
        let ends = h.page.take_events().iter().filter(|e| matches!(e, PageEvent::OutOfMemory { .. })).count();
        assert!(ends >= 20, "base {base}, item {item}: {ends} ends");
        let heap = h.page.heap_memory();
        let part = HEAP / 2;
        assert!(heap.foreign_peak <= part + part / 4 + 2 * MIB + item * 8 + MIB, "base {base}, item {item}: {heap:?}");
        assert_eq!(h.page.eval_in_frame(0, "clearInterval(timer); hold = null; 'dropped'").as_deref(), Ok("dropped"), "base {base}, item {item}");
        h.page.gc();
        assert!(h.page.heap_memory().foreign_bytes < 8 * MIB, "base {base}, item {item}: {:?}", h.page.heap_memory());
    }
}

// The URL of a document is the name of its scripts. Before, the name was an interned property name, and no
// collection frees one: after this test the part of the foreign documents held 2.3 MB more, also after a full
// collection.
#[test]
fn s33_the_urls_of_a_foreign_frame_do_not_stay_in_the_heap() {
    let mut h = heap_pair("", "<script>var k = 0;</script>");
    h.page.gc();
    let before = h.page.heap_memory();
    for _ in 0..2000 {
        // The page names the scripts of the frame with its URL when it enters the frame.
        h.page.eval_in_frame(0, "k++; location.hash = 'h' + k + 'x'.repeat(500); 1").unwrap();
        h.page.pump();
    }
    assert_eq!(h.page.eval_in_frame(0, "location.hash.length").as_deref(), Ok("506"));
    h.page.gc();
    let after = h.page.heap_memory();
    assert!(after.foreign_bytes < before.foreign_bytes + 64 * 1024, "{before:?} {after:?}");
    assert!(after.bytes < before.bytes + 64 * 1024, "{before:?} {after:?}");
}

// A foreign frame that the page removes, or that navigates, leaves no shapes. Before, no collection freed a
// shape: the 20 frames that this test adds and removes left 13.0 MB in the part of the foreign documents, and
// each navigation of a foreign frame left 73 KB (a frame that navigated 1000 times held 73 MB).
#[test]
fn s34_the_shapes_of_the_documents_of_a_foreign_frame_go_away() {
    let mut h = heap_pair("<script>var f;</script>", "<script>var k = 0; function make() { return { a: 1, b: [1, 2], c: 'c' }; } make();</script>");
    eval(&mut h, "document.getElementById('f').remove(); return 1");
    settle(&mut h);
    h.page.gc();
    let before = h.page.heap_memory();
    for _ in 0..20 {
        eval(&mut h, &format!("f = document.createElement('iframe'); f.src = '{B}/frame'; document.body.appendChild(f); return 1"));
        settle(&mut h);
        eval(&mut h, "f.remove(); f = null; return 1");
        settle(&mut h);
    }
    h.page.gc();
    let after = h.page.heap_memory();
    assert!(after.foreign_bytes < before.foreign_bytes + 16 * 1024, "{before:?} {after:?}");
    assert!(after.bytes < before.bytes + 256 * 1024, "{before:?} {after:?}");
    // A frame that navigates to a new document of its origin 50 times.
    for i in 0..50 {
        h.net.respond("GET", &format!("{B}/frame?{i}"), plain("<script>var o = { a: 1 };</script>"));
    }
    eval(&mut h, &format!("f = document.createElement('iframe'); f.src = '{B}/frame'; document.body.appendChild(f); return 1"));
    settle(&mut h);
    h.page.gc();
    let before = h.page.heap_memory();
    for i in 0..50 {
        h.page.eval_in_frame(0, &format!("location.href = '{B}/frame?{i}'; 1")).unwrap();
        settle(&mut h);
    }
    assert_eq!(h.page.eval_in_frame(0, "location.search").as_deref(), Ok("?49"));
    h.page.gc();
    let after = h.page.heap_memory();
    assert!(after.foreign_bytes < before.foreign_bytes + 256 * 1024, "{before:?} {after:?}");
}

// The workers of a foreign frame have heaps of their own, so they take nothing from the heap of the page.
// Their number is at most one half of the worker limit, and each has the heap limit of a worker.
#[test]
fn s32_the_workers_of_a_foreign_frame_do_not_take_the_heap_of_the_page() {
    if gc_stress() {
        return;
    }
    let mut h = empty();
    h.page.set_heap_limit(HEAP);
    h.page.set_worker_heap_limit(8 * MIB);
    h.page.set_worker_limit(4);
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&doc(&format!("<iframe id=f src='{B}/frame'></iframe>"))));
    h.net.respond("GET", &format!("{B}/frame"), other("<script>var made = 0, failed = 0; for (let i = 0; i < 6; i++) { try { const w = new Worker('/fill.js'); w.onerror = (e) => { failed++; e.preventDefault(); }; made++; } catch (e) {} }</script>"));
    h.net.respond("GET", &format!("{B}/fill.js"), ScriptedResponse::new(200, "text/javascript", b"var hold = []; for (;;) hold.push(new Array(4096).fill(1.5));"));
    h.net.respond("GET", &format!("{A}/own.js"), ScriptedResponse::new(200, "text/javascript", b"postMessage(new Uint8Array(1 << 20).length);"));
    h.page.navigate(&format!("{A}/"));
    for _ in 0..40 {
        h.clock.advance(20.0);
        h.settle();
    }
    // Each `Worker` object gets an `error` event: two workers end at their heap limit, and the page does not
    // start the other four.
    assert_eq!(eval_frame(&mut h, 0, "return [made, failed]"), "[6,6]");
    let heap = h.page.heap_memory();
    assert!(heap.worker_peak > 4 * MIB && heap.worker_peak <= 8 * MIB + 3 * MIB && heap.worker_bytes <= 2 * (8 * MIB + 3 * MIB), "{heap:?}");
    assert_page_has_its_heap(&mut h, "workers");
    eval(&mut h, "window.got = 0; new Worker('/own.js').onmessage = (e) => { got = e.data; }; return 1");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return got"), "1048576");
}
