//! Attack tests for the bindings of the frames of another origin (a security review, 2026-12-12).
//! Each test states the safe behavior. A test that fails shows a defect: the comment above it has the attack,
//! the severity, and the root cause. The page is at `http://a.test`; the other origin is `http://b.test`.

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


// The attack: the page has a frame of its own origin. It asks for a `javascript:` URL in that frame
// (`window.open(url, name)`) after it started a navigation of the frame to another origin. The page checks the
// origin of the frame when the script asks, and it runs the URL later, in the document that the frame shows then.
// Severity: critical. The script of the page runs in the document of the other origin.
// Root cause: `Page::navigate_other` (`crates/gloria/src/frames.rs`, lines 947 to 958) compares the origins and
// then puts the request into `Page::later`. `Page::run_later` (`crates/gloria/src/page.rs`, line 2433) gives it
// to `navigate_with`, which calls `run_javascript_url` without a second check. `pump` handles the network
// events between the two, so the frame can get a new document. `install_frame_document` does not remove the
// requests in `later` for the frame.
#[test]
fn h01_a_javascript_url_that_waits_runs_in_the_next_document_of_the_frame() {
    let trigger = ScriptedResponse::new(200, "text/javascript", b"window.open('javascript:void(window.pwned = secret)', 'kid');");
    let mut h = page("<iframe id=f name=kid></iframe>", &[(&format!("{B}/frame"), other("")), (&format!("{A}/trigger.js"), trigger)]);
    eval(&mut h, "const s = document.createElement('script'); s.src = '/trigger.js'; document.head.appendChild(s); document.getElementById('f').src = 'http://b.test/frame'; return 1");
    settle(&mut h);
    assert_eq!(eval_frame(&mut h, 0, "return [location.href, typeof pwned]"), r#"["http://b.test/frame","undefined"]"#);
}
