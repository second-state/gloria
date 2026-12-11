//! The two budgets of a page for memory that its scripts control (`gloria::budget`): the messages that wait
//! (`Page::set_message_limit`, `Page::message_memory`), and the Blob objects with the `blob:` URLs
//! (`Page::set_blob_limit`, `Page::blob_memory`).
//!
//! Each test reads the number of a budget after each step: it rises when a script makes a thing, and it falls
//! by the same number when the thing goes away. A foreign document (a document whose origin is not the origin
//! of the document of the page) and its workers get at most one half of a limit.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;

use common::{empty, Harness};
use gloria::budget::{DEFAULT_BLOB_BYTES, DEFAULT_MESSAGE_BYTES};
use gloria::host::{Clock, ScriptedResponse};


const A: &str = "http://a.test";
const B: &str = "http://b.test";
const KIB: usize = 1024;

/// The script of a worker that evaluates the text of each message and keeps the result in `r`.
const EVAL: &str = "onmessage = (e) => { try { self.r = (0, eval)(e.data); } catch (x) { self.r = 'throws ' + x.name; } };";

/// `attempt(f)` gives the result of a function as text, or the name of its error.
const TOOLS: &str = "<script>var keep = []; var heard = []; onmessage = (e) => { heard.push(typeof e.data === 'string' ? e.data.length : e.data); };
function attempt(f) { try { return String(f()); } catch (e) { return 'throws ' + e.name; } }</script>";

fn script(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200, "text/javascript", body.as_bytes())
}

/// Pumps the page until no request is open, no task waits, and the display list is current. The request for
/// `/never.js` can stay open: the function then stops after some pumps.
fn run(h: &mut Harness) {
    for _ in 0..30 {
        h.clock.advance(20.0);
        let pump = h.page.pump();
        let due = pump.next_timer.is_some_and(|t| t <= h.clock.now());
        if !pump.loading && !pump.needs_paint && !due {
            return;
        }
    }
}

/// A page at `http://a.test/` with this body. Each origin has an empty document at `/frame`, the worker script
/// `/eval.js`, and the worker script `/never.js`, whose response does not come until the test releases it.
fn page(body: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}{body}</body>")));
    for origin in [A, B] {
        h.net.respond("GET", &format!("{origin}/frame"), ScriptedResponse::html(&format!("<!doctype html><body>{TOOLS}</body>")));
        h.net.respond("GET", &format!("{origin}/other"), ScriptedResponse::html("<!doctype html><body>other</body>"));
        h.net.respond("GET", &format!("{origin}/eval.js"), script(EVAL));
        h.net.respond("GET", &format!("{origin}/never.js"), script(""));
        h.net.hold("GET", &format!("{origin}/never.js"));
    }
    h.page.navigate(&format!("{A}/"));
    run(&mut h);
    h
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn eval_frame(h: &mut Harness, code: &str) -> String {
    h.page.eval_in_frame(0, code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// Collects the heap of the page. The page must be current: the list of the changes of the tree holds values.
fn collect(h: &mut Harness) {
    run(h);
    h.page.gc();
}

fn warnings(h: &mut Harness) -> usize {
    h.page.take_log().into_iter().filter(|l| l.text.contains("dropped a message")).count()
}

// ---- The messages that wait ----

#[test]
fn a_message_for_a_worker_counts_until_the_worker_gets_it() {
    let mut h = page("");
    assert_eq!(h.page.message_memory(), 0);
    // The script of the worker does not come: the messages wait.
    eval(&mut h, "globalThis.w = new Worker('/never.js'); w.postMessage(new ArrayBuffer(1000)); 0");
    let one = h.page.message_memory();
    assert!((1000..1100).contains(&one), "{one}");
    eval(&mut h, "w.postMessage(new ArrayBuffer(1000)); 0");
    assert_eq!(h.page.message_memory(), 2 * one);
    run(&mut h);
    assert_eq!(h.page.message_memory(), 2 * one);
    h.net.release("GET", &format!("{A}/never.js"));
    run(&mut h);
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn the_messages_of_a_worker_that_ends_go_back() {
    let mut h = page("");
    eval(&mut h, "globalThis.w = new Worker('/never.js'); for (let i = 0; i < 5; i++) w.postMessage('x'.repeat(1000)); 0");
    assert!(h.page.message_memory() >= 5000);
    eval(&mut h, "w.terminate(); 0");
    assert_eq!(h.page.message_memory(), 0);
    // The same for a worker whose `Worker` object the page drops with its document.
    eval(&mut h, "globalThis.w = new Worker('/never.js'); w.postMessage('x'.repeat(1000)); 0");
    assert!(h.page.message_memory() >= 1000);
    h.page.navigate(&format!("{A}/other"));
    run(&mut h);
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn the_limit_of_the_page_is_for_all_receivers_together() {
    let mut h = page("");
    h.page.set_message_limit(1000 * KIB);
    // Each worker has its own queue, and each queue takes 64 MiB. The page takes 1000 KiB.
    let code = "globalThis.ws = []; globalThis.sent = []; for (let i = 0; i < 4; i++) { const w = new Worker('/never.js'); ws.push(w); sent.push(attempt(() => w.postMessage(new ArrayBuffer(400 * 1024)))); } sent.join()";
    assert_eq!(eval(&mut h, code), "undefined,undefined,throws QuotaExceededError,throws QuotaExceededError");
    let held = h.page.message_memory();
    assert!((800 * KIB..1000 * KIB).contains(&held), "{held}");
    // A small message has a place.
    assert_eq!(eval(&mut h, "attempt(() => ws[3].postMessage(1))"), "undefined");
    // The page works: the workers end, and a new worker gets a message and answers.
    eval(&mut h, "for (const w of ws) w.terminate(); 0");
    assert_eq!(h.page.message_memory(), 0);
    eval(&mut h, "globalThis.e = new Worker('data:text/javascript,onmessage = (m) => postMessage(m.data.byteLength)'); e.onmessage = (m) => { heard.push(m.data); }; e.postMessage(new ArrayBuffer(900 * 1024)); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "heard.join()"), "921600");
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn a_flood_from_a_worker_stops_at_the_limit() {
    let mut h = page("");
    h.page.set_message_limit(1000 * KIB);
    eval(&mut h, "globalThis.w = new Worker('/eval.js'); globalThis.got = 0; w.onmessage = () => { got++; }; 0");
    run(&mut h);
    // The owner gets no message while the task of the worker runs: the messages wait.
    eval(&mut h, "w.postMessage(`let n = 0; let name = ''; try { for (;;) { postMessage(new ArrayBuffer(100 * 1024)); n++; } } catch (e) { name = e.name; } n + name`); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "got"), "9");
    assert_eq!(h.page.message_memory(), 0);
    eval(&mut h, "w.onmessage = (e) => { heard.push(e.data); }; w.postMessage(`postMessage(r)`); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "heard.join()"), "9QuotaExceededError");
}

#[test]
fn a_message_for_a_port_of_another_heap_counts() {
    let mut h = page("");
    h.page.set_message_limit(1000 * KIB);
    eval(&mut h, "globalThis.w = new Worker('/never.js'); globalThis.c = new MessageChannel(); w.postMessage(0, [c.port2]); 0");
    let before = h.page.message_memory();
    eval(&mut h, "c.port1.postMessage(new ArrayBuffer(600 * 1024)); 0");
    let held = h.page.message_memory();
    assert!((600 * KIB..601 * KIB).contains(&(held - before)), "{held}");
    assert_eq!(eval(&mut h, "attempt(() => c.port1.postMessage(new ArrayBuffer(600 * 1024)))"), "throws QuotaExceededError");
    assert_eq!(h.page.message_memory(), held);
    // The message stays when its sender closes: the other port gets it.
    eval(&mut h, "c.port1.close(); 0");
    assert_eq!(h.page.message_memory(), held);
    eval(&mut h, "w.terminate(); 0");
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn the_messages_that_a_port_takes_to_another_heap_count() {
    let mut h = page("");
    // The second port has a message that it did not dispatch. The message is in the heap of the page.
    eval(&mut h, "globalThis.w = new Worker('/never.js'); globalThis.c = new MessageChannel(); c.port1.postMessage(new ArrayBuffer(5000)); 0");
    assert_eq!(h.page.message_memory(), 0);
    // The port goes to the worker, and its message goes with it.
    assert_eq!(eval(&mut h, "attempt(() => w.postMessage(0, [c.port2]))"), "undefined");
    let held = h.page.message_memory();
    assert!((5000..5200).contains(&held), "{held}");
    eval(&mut h, "w.terminate(); 0");
    assert_eq!(h.page.message_memory(), 0);
    // With a small limit, the message that moves the port does not go, and nothing stays.
    h.page.set_message_limit(1000);
    eval(&mut h, "globalThis.w = new Worker('/never.js'); globalThis.c = new MessageChannel(); c.port1.postMessage(new ArrayBuffer(5000)); 0");
    assert_eq!(eval(&mut h, "attempt(() => w.postMessage(0, [c.port2]))"), "throws QuotaExceededError");
    assert_eq!(h.page.message_memory(), 0);
    // The page tells the ports that stayed that their other ports closed. Then no pipe is there.
    run(&mut h);
    assert_eq!(h.page.worker_stats().port_ends, 0);
    assert_eq!(eval(&mut h, "attempt(() => w.postMessage(1))"), "undefined");
}

#[test]
fn a_message_for_a_window_of_another_origin_counts_until_its_task() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    eval(&mut h, "frames[0].postMessage('x'.repeat(3000), '*'); 0");
    let held = h.page.message_memory();
    assert!((3000..3100).contains(&held), "{held}");
    run(&mut h);
    assert_eq!(h.page.message_memory(), 0);
    assert_eq!(eval_frame(&mut h, "heard.join()"), "3000");
    // Over the limit, the message does not go, and the console log gets a line.
    h.page.set_message_limit(2000);
    h.page.take_log();
    eval(&mut h, "frames[0].postMessage('x'.repeat(3000), '*'); 0");
    assert_eq!(h.page.message_memory(), 0);
    assert_eq!(warnings(&mut h), 1);
    eval(&mut h, "frames[0].postMessage('x'.repeat(1000), '*'); 0");
    run(&mut h);
    assert_eq!(eval_frame(&mut h, "heard.join()"), "3000,1000");
    assert_eq!(h.page.message_memory(), 0);
}

#[test]
fn the_foreign_documents_and_their_workers_get_one_half_of_the_messages() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    h.page.set_message_limit(1000 * KIB);
    // A worker of the foreign document: its queue is in the half of the foreign documents.
    let code = "globalThis.w = new Worker('/never.js'); [0, 1].map(() => attempt(() => w.postMessage(new ArrayBuffer(300 * 1024)))).join()";
    assert_eq!(eval_frame(&mut h, code), "undefined,throws QuotaExceededError");
    // A message for the window of the page is in that half also.
    h.page.take_log();
    eval_frame(&mut h, "parent.postMessage('x'.repeat(300 * 1024), '*'); 0");
    assert_eq!(warnings(&mut h), 1);
    let held = h.page.message_memory();
    assert!((300 * KIB..301 * KIB).contains(&held), "{held}");
    // The page has the other half, and more: the foreign documents do not use all of their half.
    assert_eq!(eval(&mut h, "globalThis.w = new Worker('/never.js'); attempt(() => w.postMessage(new ArrayBuffer(650 * 1024)))"), "undefined");
    assert_eq!(eval(&mut h, "attempt(() => w.postMessage(new ArrayBuffer(100 * 1024)))"), "throws QuotaExceededError");
    // The frame goes away: its worker ends, and the messages go back.
    eval(&mut h, "document.querySelector('iframe').remove(); 0");
    run(&mut h);
    let held = h.page.message_memory();
    assert!((650 * KIB..651 * KIB).contains(&held), "{held}");
}

#[test]
fn the_default_limit_of_the_messages_is_two_queues() {
    let mut h = page("");
    // One queue takes 64 MiB. The third worker gets no message of 60 MiB: the page has 128 MiB.
    let code = "globalThis.ws = []; globalThis.sent = []; for (let i = 0; i < 3; i++) { const w = new Worker('/never.js'); ws.push(w); const b = new ArrayBuffer(60 << 20); sent.push(attempt(() => w.postMessage(b, [b]))); } sent.join()";
    assert_eq!(eval(&mut h, code), "undefined,undefined,throws QuotaExceededError");
    assert!(h.page.message_memory() <= DEFAULT_MESSAGE_BYTES);
    eval(&mut h, "for (const w of ws) w.terminate(); 0");
    assert_eq!(h.page.message_memory(), 0);
}

// ---- Blob objects and `blob:` URLs ----

#[test]
fn a_blob_counts_until_the_collector_frees_it() {
    let mut h = page("");
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), 0);
    eval(&mut h, "globalThis.b = new Blob([new Uint8Array(1000), 'abc']); 0");
    assert_eq!(h.page.blob_memory(), 1003);
    // A slice has a copy of its bytes. A File object is a Blob object.
    eval(&mut h, "globalThis.s = b.slice(0, 100); globalThis.f = new File([b, b], 'two'); 0");
    assert_eq!(h.page.blob_memory(), 1003 + 100 + 2006);
    // An empty Blob object holds nothing.
    eval(&mut h, "globalThis.e = new Blob(); 0");
    assert_eq!(h.page.blob_memory(), 3109);
    eval(&mut h, "b = null; f = null; 0");
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), 100);
    eval(&mut h, "s = null; 0");
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), 0);
}

#[test]
fn a_blob_url_counts_until_revoke() {
    let mut h = page("");
    collect(&mut h);
    eval(&mut h, "globalThis.b = new Blob([new Uint8Array(1000)], { type: 'text/plain' }); 0");
    assert_eq!(h.page.blob_memory(), 1000);
    // The URL has a copy of the bytes, the text of the URL, and the text of the type.
    let url = eval(&mut h, "globalThis.u = URL.createObjectURL(b); u");
    let entry = 1000 + url.len() + "text/plain".len();
    assert_eq!(h.page.blob_memory(), 1000 + entry);
    // The URL keeps its bytes when the collector frees the Blob object.
    eval(&mut h, "b = null; 0");
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), entry);
    eval(&mut h, "globalThis.size = -1; fetch(u).then((r) => r.arrayBuffer()).then((x) => { size = x.byteLength; }); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "size"), "1000");
    eval(&mut h, "URL.revokeObjectURL(u); 0");
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), 0);
}

#[test]
fn a_script_that_needs_more_than_the_limit_gets_a_range_error() {
    let mut h = page("<canvas id=c width=8 height=8></canvas>");
    collect(&mut h);
    h.page.set_blob_limit(10_000);
    assert_eq!(eval(&mut h, "attempt(() => new Blob([new Uint8Array(20000)]).size)"), "throws RangeError");
    assert_eq!(eval(&mut h, "attempt(() => new File([new Uint8Array(20000)], 'f').size)"), "throws RangeError");
    assert_eq!(h.page.blob_memory(), 0);
    // A flood stops at the limit.
    assert_eq!(eval(&mut h, "attempt(() => { for (;;) keep.push(new Blob([new Uint8Array(1000)])); })"), "throws RangeError");
    assert_eq!(h.page.blob_memory(), 10_000);
    assert_eq!(eval(&mut h, "keep.length"), "10");
    assert_eq!(eval(&mut h, "attempt(() => keep[0].slice(0, 10).size)"), "throws RangeError");
    assert_eq!(eval(&mut h, "attempt(() => URL.createObjectURL(keep[0]))"), "throws RangeError");
    // The other ways to make a Blob object.
    eval(&mut h, "globalThis.names = []; new Response(new Uint8Array(100)).blob().catch((e) => names.push(e.name)); document.getElementById('c').toBlob((b) => names.push(String(b))); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "names.join()"), "RangeError,null");
    eval(&mut h, "globalThis.x = new XMLHttpRequest(); x.open('GET', '/eval.js'); x.responseType = 'blob'; x.send(); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "x.readyState + ' ' + attempt(() => x.response.size)"), "4 throws RangeError");
    // The page works after that: the script drops its Blob objects, and it makes new ones.
    eval(&mut h, "keep.length = 5; 0");
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), 5000);
    assert_eq!(eval(&mut h, "globalThis.t = ''; new Blob(['works']).text().then((x) => { t = x; }); attempt(() => URL.createObjectURL(keep[0]).slice(0, 5))"), "blob:");
    run(&mut h);
    assert_eq!(eval(&mut h, "t"), "works");
}

#[test]
fn a_loop_that_drops_its_blobs_does_not_come_to_the_limit() {
    let mut h = page("");
    collect(&mut h);
    h.page.set_blob_limit(100_000);
    // The collector counts objects, and 1000 objects are few. The page asks it to run.
    assert_eq!(eval(&mut h, "attempt(() => { let n = 0; for (let i = 0; i < 1000; i++) n += new Blob([new Uint8Array(1000)]).size; return n; })"), "1000000");
    assert!(h.page.blob_memory() <= 100_000);
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), 0);
}

#[test]
fn the_blob_urls_of_a_worker_go_away_with_the_worker() {
    let mut h = page("");
    collect(&mut h);
    eval(&mut h, "globalThis.w = new Worker('/eval.js'); w.onmessage = (e) => { heard.push(e.data); }; w.postMessage(`self.b = new Blob([new Uint8Array(1000)]); self.u = URL.createObjectURL(b); postMessage(u)`); 0");
    run(&mut h);
    let url = eval(&mut h, "heard[0]");
    assert!(url.starts_with("blob:http://a.test/"), "{url}");
    assert_eq!(h.page.blob_memory(), 2000 + url.len());
    // The owner has the origin of the worker: it reads the URL.
    eval(&mut h, "globalThis.size = -1; fetch(heard[0]).then((r) => r.arrayBuffer()).then((x) => { size = x.byteLength; }); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "size"), "1000");
    eval(&mut h, "w.terminate(); 0");
    run(&mut h);
    assert_eq!(h.page.blob_memory(), 0);
    eval(&mut h, "globalThis.failed = ''; fetch(heard[0]).catch((e) => { failed = e.name; }); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "failed"), "TypeError");
    // The same for a worker that ends itself.
    eval(&mut h, "globalThis.v = new Worker('/eval.js'); v.postMessage(`URL.createObjectURL(new Blob([new Uint8Array(1000)])); close()`); 0");
    run(&mut h);
    assert_eq!(h.page.worker_stats().engines, 0);
    assert_eq!(h.page.blob_memory(), 0);
}

#[test]
fn the_blob_urls_of_a_frame_go_away_with_its_document() {
    let mut h = page(&format!("<iframe src='{A}/frame'></iframe>"));
    collect(&mut h);
    let top = eval(&mut h, "globalThis.u = URL.createObjectURL(new Blob(['top'])); u");
    collect(&mut h);
    let top_entry = 3 + top.len();
    assert_eq!(h.page.blob_memory(), top_entry);
    let url = eval_frame(&mut h, "globalThis.u = URL.createObjectURL(new Blob([new Uint8Array(1000)])); u");
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), top_entry + 1000 + url.len());
    // The frame shows another document: the URLs of the first document go away. The URL of the page stays.
    eval(&mut h, &format!("globalThis.old = frames[0].u; document.querySelector('iframe').src = '{A}/other'; 0"));
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), top_entry);
    eval(&mut h, "globalThis.seen = []; fetch(old).catch((e) => seen.push(e.name)); fetch(u).then((r) => r.text()).then((x) => seen.push(x)); 0");
    run(&mut h);
    assert_eq!(eval(&mut h, "seen.sort().join()"), "TypeError,top");
    // The same when the element of the frame leaves the document.
    eval_frame(&mut h, "URL.createObjectURL(new Blob([new Uint8Array(1000)])); 0");
    assert!(h.page.blob_memory() > top_entry + 1000);
    eval(&mut h, "document.querySelector('iframe').remove(); 0");
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), top_entry);
}

#[test]
fn the_blobs_of_a_page_go_away_with_its_document() {
    let mut h = page("");
    eval(&mut h, "keep.push(new Blob([new Uint8Array(1000)])); URL.createObjectURL(keep[0]); 0");
    assert!(h.page.blob_memory() > 2000);
    h.page.navigate(&format!("{A}/other"));
    collect(&mut h);
    assert_eq!(h.page.blob_memory(), 0);
}

#[test]
fn the_foreign_documents_and_their_workers_get_one_half_of_the_blobs() {
    let mut h = page(&format!("<iframe src='{B}/frame'></iframe>"));
    collect(&mut h);
    h.page.set_blob_limit(100_000);
    assert_eq!(eval_frame(&mut h, "attempt(() => { for (;;) keep.push(new Blob([new Uint8Array(10000)])); })"), "throws RangeError");
    assert_eq!(eval_frame(&mut h, "keep.length"), "5");
    assert_eq!(h.page.blob_memory(), 50_000);
    assert_eq!(eval_frame(&mut h, "attempt(() => URL.createObjectURL(keep[0]))"), "throws RangeError");
    // A worker of the foreign document is foreign.
    eval_frame(&mut h, "globalThis.w = new Worker('/eval.js'); w.onmessage = (e) => { heard.push(e.data); }; w.postMessage(`new Blob([new Uint8Array(10000)]).size`); w.postMessage(`postMessage(r)`); 0");
    run(&mut h);
    assert_eq!(eval_frame(&mut h, "heard.join()"), "throws RangeError");
    // The page has the other half.
    assert_eq!(eval(&mut h, "attempt(() => { for (;;) keep.push(new Blob([new Uint8Array(10000)])); })"), "throws RangeError");
    assert_eq!(eval(&mut h, "keep.length"), "5");
    assert_eq!(h.page.blob_memory(), 100_000);
}

#[test]
fn the_defaults() {
    assert_eq!(DEFAULT_MESSAGE_BYTES, 128 << 20);
    assert_eq!(DEFAULT_BLOB_BYTES, 256 << 20);
    let mut h = page("");
    // A limit of 0 stops each thing that has bytes.
    h.page.set_blob_limit(0);
    h.page.set_message_limit(0);
    assert_eq!(eval(&mut h, "attempt(() => new Blob(['a']).size)"), "throws RangeError");
    assert_eq!(eval(&mut h, "attempt(() => new Blob([]).size)"), "0");
    assert_eq!(eval(&mut h, "globalThis.w = new Worker('/never.js'); attempt(() => w.postMessage(1))"), "throws QuotaExceededError");
}
