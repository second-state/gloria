//! The attack tests of an independent review of the file control (`input/picker.rs`, `forms.rs`, `js/dom.js`).

mod common;

use common::{empty, harness, Harness, PLAIN};
use gloria::dom::NodeId;
use gloria::host::ScriptedResponse;
use gloria::input::{PickedFile, PickerKind};
use gloria::navigate::PageEvent;

const A: &str = "http://a.test";
const B: &str = "http://b.test";
const START: &str = "<script>const $ = (s) => document.getElementById(s); const names = (i) => [...i.files].map((f) => f.name).join();</script>";

fn page(body: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{START}<body>{body}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("String((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn file(name: &str, mime_type: &str, bytes: &[u8]) -> PickedFile {
    PickedFile { name: name.into(), mime_type: mime_type.into(), last_modified: 1234.0, bytes: bytes.to_vec() }
}

fn asked(h: &mut Harness) -> Vec<NodeId> {
    let node = |e| match e {
        PageEvent::PickerRequested { node, kind: PickerKind::Files { .. }, .. } => Some(node),
        _ => None,
    };
    h.page.take_events().into_iter().filter_map(node).collect()
}

/// A page often makes a file control only for the picker and does not put it into the tree.
#[test]
fn a_control_that_is_not_in_the_tree() {
    let mut h = page("<button id=b onclick=\"const i = document.createElement('input'); i.type = 'file'; i.onchange = () => { globalThis.got = names(i); }; i.click()\">b</button>");
    h.click_id("b");
    let nodes = asked(&mut h);
    assert_eq!(nodes.len(), 1);
    // The collector does not free the control while the picker is open.
    h.page.gc();
    assert!(h.page.set_picked_files(nodes[0], vec![file("a.txt", "", b"hello")]));
    assert_eq!(eval(&mut h, "return globalThis.got"), "a.txt");
}

/// One action of the user opens one picker.
#[test]
fn one_action_gives_one_picker() {
    let mut h = page("<button id=b onclick='for (let i = 0; i < 100; i++) { $(\"i\").click(); $(\"j\").click(); $(\"d\").click(); }'>b</button><input type=file id=i><input type=file id=j><input type=color id=d>");
    h.click_id("b");
    h.settle();
    let count = |h: &mut Harness| h.page.take_events().iter().filter(|e| matches!(e, PageEvent::PickerRequested { .. })).count();
    assert_eq!(count(&mut h), 1);
    eval(&mut h, "$('i').click()");
    assert_eq!(count(&mut h), 0);
    h.click_id("j");
    assert_eq!(count(&mut h), 1);
}

/// The control goes away while the picker is open, and other controls come: they do not get the files.
#[test]
fn a_late_answer_goes_to_no_other_control() {
    let remove = "$('i').remove(); for (let i = 0; i < 50; i++) document.createElement('p')";
    let add = "for (let i = 0; i < 400; i++) { const e = document.createElement('input'); e.type = 'file'; document.body.append(e); }";
    let found = "return [...document.querySelectorAll('input')].filter((i) => i.type === 'file' && i.files.length).length";
    let mut h = page("<input type=file id=i>");
    h.click_id("i");
    let node = asked(&mut h)[0];
    eval(&mut h, remove);
    h.settle();
    h.page.gc();
    h.page.gc();
    eval(&mut h, add);
    h.page.set_picked_files(node, vec![file("a", "", b"x")]);
    assert_eq!(eval(&mut h, found), "0");

    // Another type.
    let mut h = page("<input type=file id=i>");
    h.click_id("i");
    let node = asked(&mut h)[0];
    eval(&mut h, "$('i').type = 'text'");
    assert!(!h.page.set_picked_files(node, vec![file("a", "", b"x")]));
    assert_eq!(eval(&mut h, "return $('i').value"), "");

    // A new document: the ids of the nodes of the old heap name other nodes.
    let mut h = page("<input type=file id=i>");
    h.click_id("i");
    let node = asked(&mut h)[0];
    let many = "<input type=file>".repeat(400);
    h.page.load_html(&format!("<!doctype html>{START}{many}"), &format!("{B}/"));
    h.settle();
    h.page.gc();
    assert!(!h.page.set_picked_files(node, vec![file("a", "", b"x")]));
    assert!(!h.page.cancel_picker(node));
    assert_eq!(eval(&mut h, found), "0");
}

/// The control moves to another document, its frame goes away, or its frame shows another origin.
#[test]
fn a_late_answer_goes_to_no_other_document() {
    let inner = format!("<!doctype html>{PLAIN}{START}<input type=file id=i>");
    for step in ["adopt", "remove", "navigate"] {
        let mut h = empty();
        h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{START}<iframe id=f src='{A}/f' style='display:block;border:0'></iframe>")));
        h.net.respond("GET", &format!("{A}/f"), ScriptedResponse::html(&inner));
        h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html(&format!("{inner}{}", "<input type=file>".repeat(200))));
        h.page.navigate(&format!("{A}/"));
        h.settle();
        h.click(20.0, 10.0);
        let nodes = asked(&mut h);
        assert_eq!(nodes.len(), 1, "{step}");
        let code = match step {
            "adopt" => "document.body.append($('f').contentDocument.getElementById('i'))".to_string(),
            "remove" => "$('f').remove()".to_string(),
            _ => format!("$('f').src = '{B}/f'"),
        };
        eval(&mut h, &code);
        h.settle();
        h.page.gc();
        h.page.gc();
        assert!(!h.page.set_picked_files(nodes[0], vec![file("a", "", b"x")]), "{step}");
        h.page.cancel_picker(nodes[0]);
        if step == "navigate" {
            assert_eq!(h.page.eval_in_frame(0, "String([...document.querySelectorAll('input')].filter((i) => i.files.length).length)").unwrap(), "0");
        }
        assert_eq!(eval(&mut h, "return [...document.querySelectorAll('input')].filter((i) => i.files.length).length"), "0", "{step}");
    }
}

/// The names and the types of the host and of a script cannot end a header of a multipart body.
#[test]
fn the_headers_of_a_multipart_body() {
    let mut h = page("<form id=fm method=post enctype=multipart/form-data action=/up><input type=file id=i multiple name='n\"&#13;&#10;X: 1'><button id=s>s</button></form>");
    let i = h.id("i");
    let evil = "a\"\r\nContent-Type: evil\r\n\r\n\0b";
    assert!(h.page.set_picked_files(i, vec![file(evil, "text/html\r\nX-Evil: 1", b"one"), file("b", "Text/HTML", b"two"), file("c", "t\u{e9}", b"three")]));
    assert_eq!(eval(&mut h, "return [...$('i').files].map((f) => f.type).join('|')"), "|text/html|");
    eval(&mut h, "const t = new DataTransfer(); for (const f of $('i').files) t.items.add(f); t.items.add(new File(['x'], 'q\"\\r\\n\\0', { type: 'a\\r\\nX-Evil: 2' })); $('i').files = t.files; fetch('/fetch', { method: 'POST', body: new FormData($('fm')) })");
    h.settle();
    h.click_id("s");
    let requests = h.net.requests();
    assert_eq!(requests.len(), 2);
    for r in requests {
        let body = String::from_utf8_lossy(&r.body).to_string();
        let lines: Vec<&str> = body.split("\r\n").collect();
        assert_eq!(lines.len(), 4 * 5 + 2, "{body}");
        assert!(lines.iter().all(|l| !l.starts_with("X")), "{body}");
        assert!(lines[1].ends_with("; name=\"n%22%0D%0AX: 1\"; filename=\"a%22%0D%0AContent-Type: evil%0D%0A%0D%0A\0b\""), "{:?}", lines[1]);
    }
}

/// Many controls of a form have the same file: the body is in the budget of the messages.
#[test]
fn the_body_of_a_form_has_a_limit() {
    let mut h = page("<form id=fm method=post enctype=multipart/form-data action=/up><input type=file id=i name=n><button id=s>s</button></form><iframe name=f></iframe>");
    h.page.set_message_limit(8 << 20);
    let i = h.id("i");
    assert!(h.page.set_picked_files(i, vec![file("a", "", &vec![1; 1 << 20])]));
    eval(&mut h, "for (let i = 0; i < 2000; i++) { const e = document.createElement('input'); e.type = 'file'; e.name = 'x'; e.files = $('i').files; $('fm').append(e); }");
    h.click_id("s");
    assert_eq!(h.net.requests().len(), 0);
    assert_eq!(h.page.message_memory(), 0);
    // The body of a usual form goes out, and its bytes come back.
    eval(&mut h, "$('fm').replaceChildren($('i')); $('fm').target = 'f'; $('fm').submit()");
    h.settle();
    assert_eq!(h.net.requests().len(), 1);
    assert!(h.net.requests()[0].body.len() > 1 << 20);
    h.settle();
    assert_eq!(h.page.message_memory(), 0);
}

/// The copy of a control has a copy of its value and of the names of its files: the heap counts them.
#[test]
fn the_copies_of_a_control_count_in_the_heap() {
    let mut h = page("<input type=file id=i><textarea id=t></textarea>");
    let i = h.id("i");
    assert!(h.page.set_picked_files(i, vec![file(&"n".repeat(4 << 20), "", b"x")]));
    eval(&mut h, "$('t').value = 'v'.repeat(4 << 20)");
    h.page.set_heap_limit(128 << 20);
    for id in ["i", "t"] {
        // Each copy is garbage, so the collector frees it in time.
        eval(&mut h, &format!("for (let i = 0; i < 200; i++) $('{id}').cloneNode()"));
        assert!(h.page.heap_memory().bytes < 128 << 20, "{id}: {}", h.page.heap_memory().bytes);
        let r = h.page.eval(&format!("globalThis.all = []; for (let i = 0; i < 200; i++) all.push($('{id}').cloneNode()); all.length"));
        assert!(r.is_err(), "{id}: {r:?}");
        // The list fills the heap. The next control starts with a heap that has room.
        eval(&mut h, "globalThis.all = null");
        h.page.gc();
    }
}

/// The budget gets the bytes back when the files go away.
#[test]
fn the_bytes_come_back() {
    let mut h = page("<input type=file id=i multiple>");
    let i = h.id("i");
    assert!(h.page.set_picked_files(i, vec![file("a", "", &[1; 100_000]), file("b", "", &[1; 50_000])]));
    assert_eq!(h.page.blob_memory(), 150_000);
    eval(&mut h, "globalThis.part = $('i').files[0].slice(0, 10); globalThis.f = new FormData(); f.append('a', $('i').files[0]); $('i').value = ''");
    h.page.gc();
    assert!(h.page.blob_memory() >= 100_000);
    eval(&mut h, "globalThis.part = globalThis.f = null");
    h.page.gc();
    assert_eq!(h.page.blob_memory(), 0);
    // The document goes away.
    assert!(h.page.set_picked_files(i, vec![file("a", "", &[1; 100_000])]));
    h.page.load_html("<p>x", &format!("{B}/"));
    h.settle();
    assert_eq!(h.page.blob_memory(), 0);
}

/// A File goes to another document or to a worker as a copy of its bytes, and only if a script of its document sends it.
#[test]
fn a_file_in_a_message() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{START}<input type=file id=i><iframe id=f src='{B}/f'></iframe><script>onmessage = (e) => globalThis.got = e.data;</script>")));
    h.net.respond("GET", &format!("{B}/f"), ScriptedResponse::html("<script>onmessage = async (e) => parent.postMessage([e.data[0] instanceof File, e.data[0].name, await e.data[0].text(), typeof e.data[0].path].join(), '*')</script>"));
    h.net.respond("GET", &format!("{A}/w.js"), ScriptedResponse::new(200, "text/javascript", b"onmessage = async (e) => postMessage([e.data[0] instanceof File, e.data[0].name, await e.data[0].text()].join())"));
    h.page.navigate(&format!("{A}/"));
    h.settle();
    let i = h.id("i");
    assert!(h.page.set_picked_files(i, vec![file("/home/me/a.txt", "", b"hello")]));
    eval(&mut h, "frames[0].postMessage($('i').files, '*')");
    for _ in 0..5 {
        h.clock.advance(1.0);
        h.settle();
    }
    assert_eq!(eval(&mut h, "return globalThis.got"), "true,a.txt,hello,undefined");
    eval(&mut h, "const w = new Worker('/w.js'); w.onmessage = (e) => globalThis.got = 'w' + e.data; w.postMessage($('i').files)");
    for _ in 0..5 {
        h.clock.advance(1.0);
        h.settle();
    }
    assert_eq!(eval(&mut h, "return globalThis.got"), "wtrue,a.txt,hello");
}
