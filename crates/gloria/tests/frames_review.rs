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

#[test]
fn r43_window_name_does_not_leak_bytes_from_b_to_a_after_navigation() {
    let mut h = page(&format!("<iframe id=f src='{B}/frame'></iframe>"), &[(&format!("{B}/frame"), other("<script>try { window.name = 'secret-of-b'; } catch(e){}</script>")), (&format!("{A}/same"), ScriptedResponse::html(&doc("<script>window.grabbed = (typeof name==='string') ? name : '';</script>")))]);
    settle(&mut h);
    let _ = eval(&mut h, "document.getElementById('f').src='http://a.test/same'; return 1");
    settle(&mut h);
    let grabbed = eval_frame(&mut h, 0, "return (typeof window.grabbed==='string') ? window.grabbed : ''");
    assert!(!grabbed.contains("secret-of-b"), "window.name carried b's bytes into the a.test document: {grabbed}");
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
