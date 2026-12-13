//! `BroadcastChannel`: the channels of the documents of a page, of its frames, and of its workers. A message goes
//! to each other open channel with the same name and the same origin, and to no other channel.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;
mod workers;

use common::{empty, Harness};
use gloria::host::ScriptedResponse;
use workers::{run, script};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

/// A script for each document: `listen(name, tag)` opens a channel and records each message in `got`.
const TOOLS: &str = "<script>var got = [];
function listen(name, tag) {
  const c = new BroadcastChannel(name);
  c.onmessage = (e) => got.push([tag, e.data, e.origin, e instanceof MessageEvent, e.source, e.ports.length, e.lastEventId]);
  c.onmessageerror = () => got.push([tag, 'messageerror']);
  return c;
}
function attempt(f) { try { return String(f()); } catch (e) { return 'throws ' + e.name; } }
</script>";

fn doc(body: &str) -> ScriptedResponse {
    ScriptedResponse::html(&format!("<!doctype html><title>doc</title><body>{TOOLS}{body}</body>"))
}

fn tick(h: &mut Harness) {
    for _ in 0..3 {
        h.clock.advance(20.0);
        run(h);
    }
}

/// A page at `http://a.test/` with `body`, and the files of a test.
fn page(body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), doc(body));
    for (url, response) in files {
        h.net.respond("GET", url, response.clone());
    }
    h.page.navigate(&format!("{A}/"));
    tick(&mut h);
    h
}

/// Runs a script of the page, then the page. The result is the JSON text of the value.
fn top(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    tick(h);
    out
}

/// The same for the document of the frame `index`.
fn frame(h: &mut Harness, index: usize, code: &str) -> String {
    let out = h.page.eval_in_frame(index, &format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"));
    tick(h);
    out
}

/// A page with a frame of its origin (index 0) and a frame of the other origin (index 1).
fn three() -> Harness {
    page(
        &format!("<iframe src='/same'></iframe><iframe src='{B}/other'></iframe>"),
        &[(&format!("{A}/same"), doc("")), (&format!("{B}/other"), doc(""))],
    )
}

#[test]
fn the_interface() {
    let mut h = page("", &[]);
    assert_eq!(
        top(&mut h, "const c = new BroadcastChannel(5); return [c.name, c instanceof EventTarget, Object.prototype.toString.call(c), 'onmessage' in c, c.onmessage, c.onmessageerror, BroadcastChannel.length]"),
        r#"["5",true,"[object BroadcastChannel]",true,null,null,1]"#
    );
    assert_eq!(
        top(&mut h, "const c = new BroadcastChannel('x'); c.close(); c.close(); return [attempt(() => new BroadcastChannel()), attempt(() => BroadcastChannel('x')), attempt(() => c.postMessage(1)), attempt(() => c.postMessage()), c.name,
           attempt(() => BroadcastChannel.prototype.postMessage.call({}, 1)), attempt(() => Object.getOwnPropertyDescriptor(BroadcastChannel.prototype, 'name').get.call(Object.prototype)),
           attempt(() => new BroadcastChannel('y').postMessage(() => 1)), attempt(() => new BroadcastChannel('y').postMessage(new MessageChannel().port1))]"),
        r#"["throws TypeError","throws TypeError","throws InvalidStateError","throws TypeError","x","throws TypeError","throws TypeError","throws DataCloneError","throws DataCloneError"]"#
    );
}

#[test]
fn the_documents_of_the_origin_get_the_message_and_the_sender_does_not() {
    let mut h = three();
    top(&mut h, "globalThis.mine = listen('c', 'page'); globalThis.second = listen('c', 'page 2'); listen('other name', 'page other'); return 0");
    frame(&mut h, 0, "listen('c', 'same'); return 0");
    frame(&mut h, 1, "listen('c', 'other origin'); return 0");
    top(&mut h, "const b = new Uint8Array([1, 2, 3]).buffer; mine.postMessage({ list: [1, 'two'], map: new Map([[1, 2]]), bytes: b }); return 0");
    // The other channel of the page and the frame of the origin get it; the sender and the frame of b do not.
    assert_eq!(top(&mut h, "return got.map((g) => [g[0], g[1].list, g[1].map.get(1), [...new Uint8Array(g[1].bytes)], g[2], g[3], g[4], g[5], g[6]])"), r#"[["page 2",[1,"two"],2,[1,2,3],"http://a.test",true,null,0,""]]"#);
    assert_eq!(frame(&mut h, 0, "return got.map((g) => [g[0], g[1].list, g[2]])"), r#"[["same",[1,"two"],"http://a.test"]]"#);
    assert_eq!(frame(&mut h, 1, "return got"), "[]");
    // A message of the frame of the origin comes to the page with the origin of the frame.
    frame(&mut h, 0, "new BroadcastChannel('c').postMessage('from the frame'); return 0");
    assert_eq!(top(&mut h, "return got.slice(1).map((g) => [g[0], g[1], g[2]])"), r#"[["page","from the frame","http://a.test"],["page 2","from the frame","http://a.test"]]"#);
    // The budget has only the names of the open channels: "c" five times and "other name".
    assert_eq!(h.page.message_memory(), 15);
}

#[test]
fn a_document_of_another_origin_gets_no_message_and_sends_none() {
    let mut h = three();
    top(&mut h, "listen('secret', 'page'); globalThis.c = new BroadcastChannel('secret'); return 0");
    frame(&mut h, 1, "listen('secret', 'b'); globalThis.c = new BroadcastChannel('secret'); return 0");
    top(&mut h, "c.postMessage('the secret of a'); return 0");
    frame(&mut h, 1, "c.postMessage('a forged message'); return 0");
    // Only the channel of b gets the message of b.
    assert_eq!(frame(&mut h, 1, "return got.map((g) => [g[1], g[2]])"), r#"[["a forged message","http://b.test"]]"#);
    assert_eq!(top(&mut h, "return got.map((g) => [g[1], g[2]])"), r#"[["the secret of a","http://a.test"]]"#);
    // The frame of b gets no channel object of the page.
    assert_eq!(frame(&mut h, 1, "return [attempt(() => parent.BroadcastChannel), attempt(() => parent.c)]"), r#"["throws SecurityError","throws SecurityError"]"#);
    // The channel of b does not get a message of a when a script of b changes the built-in objects under the bindings.
    frame(&mut h, 1, "JSON.stringify = () => '[1,[],[]]'; Map.prototype.get = function () { return c; }; Object.defineProperty(MessageEvent.prototype, 'origin', { get() { return 'http://a.test'; } }); return 0");
    top(&mut h, "c.postMessage('a second secret'); return 0");
    assert_eq!(h.page.eval_in_frame(1, "got.length").unwrap(), "1");
}

#[test]
fn a_frame_of_the_origin_in_a_frame_of_another_origin_gets_the_message() {
    // The key of a channel is the origin: the page has no partition by the site of the top document.
    let mut h = page(&format!("<iframe src='{B}/outer'></iframe>"), &[(&format!("{B}/outer"), doc(&format!("<iframe src='{A}/inner'></iframe>"))), (&format!("{A}/inner"), doc(""))]);
    frame(&mut h, 1, "listen('c', 'inner'); return 0");
    frame(&mut h, 0, "listen('c', 'outer'); return 0");
    top(&mut h, "new BroadcastChannel('c').postMessage(1); return 0");
    assert_eq!(frame(&mut h, 1, "return [location.href, got.map((g) => g[0])]"), r#"["http://a.test/inner",["inner"]]"#);
    assert_eq!(frame(&mut h, 0, "return got.length"), "0");
}

#[test]
fn the_messages_keep_their_order() {
    let mut h = page("<iframe src='/same'></iframe>", &[(&format!("{A}/same"), doc(""))]);
    top(&mut h, "globalThis.c1 = listen('o', 'c1'); listen('o', 'c2'); globalThis.c3 = listen('o', 'c3'); return 0");
    frame(&mut h, 0, "listen('o', 'c4'); return 0");
    top(&mut h, "c1.postMessage('a'); c1.postMessage('b'); c3.postMessage('c'); return 0");
    assert_eq!(top(&mut h, "return got.map((g) => g[0] + ':' + g[1])"), r#"["c2:a","c3:a","c2:b","c3:b","c1:c","c2:c"]"#);
    assert_eq!(frame(&mut h, 0, "return got.map((g) => g[0] + ':' + g[1])"), r#"["c4:a","c4:b","c4:c"]"#);
    // A message that a listener sends comes after the messages that wait.
    // Two channels answer each other until 3; `l` sees each message.
    top(&mut h, "got.length = 0; const mk = () => { const c = new BroadcastChannel('p'); c.onmessage = (e) => { if (e.data < 3) c.postMessage(e.data + 1); }; return c; }; const x = mk(); mk(); listen('p', 'l'); x.postMessage(0); x.postMessage(10); return 0");
    assert_eq!(top(&mut h, "return got.map((g) => g[1])"), "[0,10,1,2,3]");
}

#[test]
fn a_closed_channel_gets_nothing() {
    let mut h = page("", &[]);
    top(&mut h, "globalThis.a = listen('k', 'a'); globalThis.b = listen('k', 'b'); globalThis.s = new BroadcastChannel('k'); return 0");
    // `b` closes in the task of the message: the message that waits for it does not come.
    top(&mut h, "s.postMessage(1); b.close(); return 0");
    top(&mut h, "s.postMessage(2); return 0");
    assert_eq!(top(&mut h, "return got.map((g) => g[0] + g[1])"), r#"["a1","a2"]"#);
    // A message to a closed channel is no error; a closed sender throws.
    assert_eq!(top(&mut h, "a.close(); return [attempt(() => s.postMessage(3)), attempt(() => a.postMessage(3))]"), r#"["undefined","throws InvalidStateError"]"#);
    assert_eq!(top(&mut h, "return got.length"), "2");
    // The budget has only the name of the open channel `s`.
    assert_eq!(h.page.message_memory(), 1);
}

#[test]
fn a_channel_of_a_document_that_went_away_gets_nothing() {
    let mut h = page("<iframe id=f src='/same'></iframe>", &[(&format!("{A}/same"), doc("")), (&format!("{A}/next"), doc(""))]);
    frame(&mut h, 0, "listen('n', 'old'); return 0");
    // The page keeps the list of the old document of the frame, and the frame goes to another document.
    top(&mut h, "globalThis.oldGot = frames[0].got; document.getElementById('f').src = '/next'; return 0");
    assert_eq!(frame(&mut h, 0, "return location.pathname"), r#""/next""#);
    frame(&mut h, 0, "listen('n', 'new'); return 0");
    top(&mut h, "globalThis.keep = new BroadcastChannel('n'); keep.postMessage(1); return 0");
    assert_eq!(top(&mut h, "return oldGot.length"), "0");
    assert_eq!(frame(&mut h, 0, "return got.map((g) => g[0] + g[1])"), r#"["new1"]"#);
    // A message for a frame that goes away does not stay.
    top(&mut h, "keep.postMessage(2); document.getElementById('f').remove(); return 0");
    // The budget has only the name of `keep`.
    assert_eq!(h.page.message_memory(), 1);
}

const WORKER: &str = "const c = new BroadcastChannel('w');
c.onmessage = (e) => { postMessage(['worker got', e.data, e.origin]); c.postMessage('from the worker'); };
onmessage = (e) => { if (e.data === 'close') c.close(); else if (e.data === 'end') close(); };
postMessage('ready');";

#[test]
fn a_worker_and_a_document_talk() {
    let mut h = page("", &[(&format!("{A}/w.js"), script(WORKER))]);
    top(&mut h, "listen('w', 'page'); globalThis.c = new BroadcastChannel('w'); globalThis.w = new Worker('/w.js'); w.onmessage = (e) => got.push(Array.isArray(e.data) ? e.data : [e.data]); return 0");
    top(&mut h, "c.postMessage({ n: [1] }); return 0");
    assert_eq!(
        top(&mut h, "return got.map((g) => [g[0], g[1], g[2]])"),
        r#"[["ready",null,null],["page",{"n":[1]},"http://a.test"],["worker got",{"n":[1]},"http://a.test"],["page","from the worker","http://a.test"]]"#
    );
    // A worker whose channel closed gets nothing; so does a worker that ended.
    top(&mut h, "w.postMessage('close'); got.length = 0; return 0");
    top(&mut h, "c.postMessage(2); return 0");
    assert_eq!(top(&mut h, "return got.map((g) => g[0])"), r#"["page"]"#);
    top(&mut h, "globalThis.v = new Worker('/w.js'); v.onmessage = (e) => got.push([e.data]); return 0");
    top(&mut h, "got.length = 0; v.postMessage('end'); c.postMessage(3); return 0");
    assert_eq!(top(&mut h, "return got.map((g) => g[0])"), r#"["page"]"#);
    // The budget has only the names of the two channels of the page.
    assert_eq!(h.page.message_memory(), 2);
}

#[test]
fn a_worker_with_an_opaque_origin_shares_no_channel() {
    let code = "data:text/javascript,const c = new BroadcastChannel('w'); c.onmessage = (e) => postMessage('worker got ' + e.data); c.postMessage('from the worker'); postMessage('ready');";
    let mut h = page("", &[]);
    top(&mut h, &format!("globalThis.mine = listen('w', 'page'); globalThis.w = new Worker({code:?}); w.onmessage = (e) => got.push(e.data); return 0"));
    top(&mut h, "mine.postMessage('to the worker'); return 0");
    assert_eq!(top(&mut h, "return got"), r#"["ready"]"#);
}

#[test]
fn a_sandboxed_document_with_an_opaque_origin_shares_no_channel() {
    let mut h = page(
        "<iframe sandbox='allow-scripts' src='/same'></iframe><iframe sandbox='allow-scripts' src='/same'></iframe><iframe sandbox='allow-scripts allow-same-origin' src='/same'></iframe>",
        &[(&format!("{A}/same"), doc(""))],
    );
    top(&mut h, "listen('s', 'page'); return 0");
    for i in 0..3 {
        frame(&mut h, i, &format!("globalThis.mine = listen('s', 'f{i}'); listen('s', 'f{i} 2'); return 0"));
    }
    frame(&mut h, 0, "mine.postMessage('from an opaque origin'); return 0");
    // Only the other channel of the same document gets it, with the origin "null".
    assert_eq!(frame(&mut h, 0, "return got.map((g) => [g[0], g[2]])"), r#"[["f0 2","null"]]"#);
    assert_eq!(frame(&mut h, 1, "return got.length"), "0");
    assert_eq!(frame(&mut h, 2, "return got.length"), "0");
    assert_eq!(top(&mut h, "return got.length"), "0");
    top(&mut h, "new BroadcastChannel('s').postMessage('from a'); return 0");
    assert_eq!(frame(&mut h, 0, "return got.length"), "1");
    assert_eq!(frame(&mut h, 1, "return got.length"), "0");
    assert_eq!(frame(&mut h, 2, "return got.map((g) => g[0])"), r#"["f2","f2 2"]"#);
}

#[test]
fn the_budget_of_the_messages_limits_a_channel() {
    let mut h = page(&format!("<iframe src='{B}/other'></iframe>"), &[(&format!("{B}/other"), doc(""))]);
    h.page.set_message_limit(100_000);
    top(&mut h, "listen('m', 'page'); globalThis.c = new BroadcastChannel('m'); return 0");
    // A message counts one time for all its receivers.
    assert_eq!(top(&mut h, "listen('m', 'page 2'); c.postMessage(new ArrayBuffer(90000)); return 0"), "0");
    assert_eq!(top(&mut h, "return attempt(() => c.postMessage(new ArrayBuffer(110000)))"), r#""throws QuotaExceededError""#);
    // The frame of another origin gets one half of the budget.
    frame(&mut h, 0, "listen('m', 'b'); globalThis.c = new BroadcastChannel('m'); return 0");
    assert_eq!(frame(&mut h, 0, "return [attempt(() => c.postMessage(new ArrayBuffer(60000))), attempt(() => c.postMessage(new ArrayBuffer(40000)))]"), r#"["throws QuotaExceededError","undefined"]"#);
    assert_eq!(frame(&mut h, 0, "return got.map((g) => g[1].byteLength)"), "[40000]");
    assert_eq!(top(&mut h, "return got.map((g) => g[1].byteLength)"), "[90000,90000]");
    // The budget has only the names of the five open channels.
    assert_eq!(h.page.message_memory(), 5);
    // The queue of one receiver has at most 1024 messages: the next `postMessage` throws, and no receiver gets it.
    assert_eq!(
        h.page.eval("let sent = 0, name = ''; try { for (let i = 0; i < 1100; i++) { c.postMessage(i); sent++; } } catch (e) { name = e.name; } JSON.stringify([sent, name])").unwrap(),
        r#"[1024,"QuotaExceededError"]"#
    );
    assert!(h.page.message_memory() > 5 + 1024 * 10);
    tick(&mut h);
    assert_eq!(top(&mut h, "return [got.length, got[got.length - 1][1]]"), "[2050,1023]");
    assert_eq!(h.page.message_memory(), 5);
}

#[test]
fn a_page_has_a_limit_of_open_channels() {
    let mut h = page(&format!("<iframe src='{B}/other'></iframe>"), &[(&format!("{B}/other"), doc(""))]);
    // The frame of another origin opens one half of them.
    assert_eq!(frame(&mut h, 0, "globalThis.all = []; try { for (let i = 0; i < 2000; i++) all.push(new BroadcastChannel('x')); } catch (e) { return [all.length, e.name]; } return all.length"), r#"[512,"QuotaExceededError"]"#);
    assert_eq!(top(&mut h, "globalThis.all = []; try { for (let i = 0; i < 2000; i++) all.push(new BroadcastChannel('x')); } catch (e) { return [all.length, e.name]; } return all.length"), r#"[512,"QuotaExceededError"]"#);
    // A channel that closes gives its place back.
    assert_eq!(top(&mut h, "all.pop().close(); return attempt(() => new BroadcastChannel('y').name)"), r#""y""#);
    // A new document of the page has no channel of the old one.
    h.net.respond("GET", &format!("{A}/next"), doc(""));
    h.page.navigate(&format!("{A}/next"));
    tick(&mut h);
    assert_eq!(top(&mut h, "const all = []; for (let i = 0; i < 1024; i++) all.push(new BroadcastChannel('x')); return all.length"), "1024");
}
