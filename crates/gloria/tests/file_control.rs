//! `input type=file` (HTML Standard, section 4.10.5.1.17; File API): the request for a picker of the host, the files
//! that a script sees, validation, the submission, and the limits. The expected values are the values of Chrome 159,
//! without the sizes of the control.

mod common;

use common::{harness, Harness, ORIGIN, PLAIN};
use gloria::input::{PickedFile, PickerKind};
use gloria::navigate::PageEvent;

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn file(name: &str, mime_type: &str, bytes: &[u8]) -> PickedFile {
    PickedFile { name: name.into(), mime_type: mime_type.into(), last_modified: 1234.0, bytes: bytes.to_vec() }
}

const START: &str = "<script>const $ = (s) => document.getElementById(s); let log = [];
    for (const t of ['input', 'change', 'cancel']) document.addEventListener(t, (e) => log.push([t, e.target.id, e.bubbles, e.cancelable].join()), true);
    const take = () => { const l = log; log = []; return l.join(' '); };</script>";

const FORM: &str = "<form id=fm method=post enctype=multipart/form-data action=/up><input type=file id=i name=n required><input type=file id=m name=m multiple accept='.txt,image/*'><button id=s>s</button></form>";

fn page(body: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{START}{body}"))
}

/// The requests for files: the id of the control, `multiple`, and `accept`.
fn requests(h: &mut Harness) -> Vec<(gloria::dom::NodeId, bool, String)> {
    let events = h.page.take_events();
    events
        .into_iter()
        .filter_map(|e| match e {
            PageEvent::PickerRequested { node, kind: PickerKind::Files { multiple, accept }, .. } => Some((node, multiple, accept)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_click_asks_the_host() {
    let mut h = page(&format!("{FORM}<input type=file id=hid hidden><label id=l for=hid>choose</label><button id=b onclick='hid.click()'>b</button><input type=file id=d disabled>"));
    // A script alone opens no picker.
    eval(&mut h, "$('i').click()");
    assert_eq!(requests(&mut h), vec![]);
    h.click_id("i");
    assert_eq!(requests(&mut h), vec![(h.id("i"), false, String::new())]);
    h.click_id("m");
    assert_eq!(requests(&mut h), vec![(h.id("m"), true, ".txt,image/*".to_string())]);
    // A hidden control opens its picker from a label and from a button.
    h.click_id("l");
    assert_eq!(requests(&mut h), vec![(h.id("hid"), false, String::new())]);
    h.click_id("b");
    assert_eq!(requests(&mut h), vec![(h.id("hid"), false, String::new())]);
    h.click_id("d");
    assert_eq!(requests(&mut h), vec![]);
    let (d, b) = (h.id("d"), h.id("b"));
    assert!(!h.page.set_picked_files(d, vec![file("a", "", b"")]));
    assert!(!h.page.set_picked_files(b, vec![file("a", "", b"")]));
}

#[test]
fn a_script_reads_the_files() {
    let mut h = page(FORM);
    assert_eq!(eval(&mut h, "return [$('i').files.length, String($('i').files), $('i').value, $('i').files === $('i').files, $('i').validity.valueMissing, $('i').matches(':invalid')]"), r#"[0,"[object FileList]","",true,true,true]"#);
    let (i, m) = (h.id("i"), h.id("m"));
    assert!(h.page.set_picked_files(i, vec![file("a.txt", "text/plain", b"hello")]));
    h.settle();
    assert_eq!(
        eval(&mut h, "const f = $('i').files[0]; return [take(), $('i').value, f.name, f.type, f.size, f.webkitRelativePath, f.lastModified, f instanceof File, $('i').validity.valid, $('i').matches(':valid'), $('i').files.item(0) === f, $('i').files.item(1), Object.keys($('i').files).join(),
            new FormData($('fm')).get('n') === f, new FormData($('fm')).get('m').name + new FormData($('fm')).get('m').size]"),
        r#"["input,i,true,false change,i,true,false","C:\\fakepath\\a.txt","a.txt","text/plain",5,"",1234,true,true,true,true,null,"0",true,"0"]"#
    );
    // One file for a control without `multiple`.
    assert!(!h.page.set_picked_files(i, vec![file("a", "", b""), file("b", "", b"")]));
    assert!(h.page.set_picked_files(m, vec![file("a.txt", "text/plain", b"one"), file("b.json", "", b"{}")]));
    assert_eq!(
        eval(&mut h, "const old = $('i').files; take(); $('i').files = $('m').files; const r = [$('i').files.length, $('i').files === $('m').files, $('i').files === old, $('i').files[1] === $('m').files[1], take()];
            $('i').value = ''; return [...r, $('i').files.length, old.length, take(), [...$('m').files].map((f) => f.name).join()]"),
        r#"[2,true,false,true,"",0,1,"","a.txt,b.json"]"#
    );
    assert_eq!(
        eval(&mut h, "const r = []; for (const v of [null, undefined, {}, []]) try { $('m').files = v; r.push($('m').files.length); } catch (e) { r.push(e.name); }
            try { $('m').value = 'x'; } catch (e) { r.push(e.name); } try { new FileList(); } catch (e) { r.push(e.name); } const t = document.createElement('input'); r.push(t.files); t.files = $('m').files; r.push(t.files, $('m').cloneNode().files.length);
            const c = structuredClone($('m').files); r.push(c.constructor.name, c.length, c[0].name, c[0] === $('m').files[0]); $('m').type = 'text'; r.push($('m').value, $('m').files); $('m').type = 'file'; r.push($('m').files.length); return r"),
        r#"[2,2,"TypeError","TypeError","InvalidStateError","TypeError",null,null,2,"FileList",2,"a.txt",false,"",null,0]"#
    );
    assert!(h.page.set_picked_files(m, vec![file("a.txt", "text/plain", b"one")]));
    assert_eq!(eval(&mut h, "$('fm').reset(); return $('m').files.length"), "0");
    h.page.check_incremental().unwrap();
}

#[test]
fn a_script_reads_the_bytes() {
    let mut h = page(FORM);
    let i = h.id("i");
    assert!(h.page.set_picked_files(i, vec![file("a.txt", "Text/Plain", "gr\u{fc}n".as_bytes())]));
    h.page.eval("globalThis.out = []; const r = new FileReader(); r.onload = () => out.push(r.result); r.readAsText($('i').files[0]); $('i').files[0].slice(0, 2).text().then((t) => out.push(t)); $('i').files[0].arrayBuffer().then((b) => { new Uint8Array(b).fill(0); return $('i').files[0].text(); }).then((t) => out.push(t))").unwrap();
    h.clock.advance(10.0);
    h.settle();
    assert_eq!(eval(&mut h, "return out.sort()"), "[\"gr\",\"gr\u{fc}n\",\"gr\u{fc}n\"]");
}

#[test]
fn the_names_have_no_directory() {
    let mut h = page(FORM);
    let m = h.id("m");
    assert!(h.page.set_picked_files(m, vec![file("/home/secret-user/a.txt", "", b"x"), file("C:\\Users\\secret-user\\b.txt", "", b"y"), file("..", "", b"")]));
    h.settle();
    // No member of the objects of a script gives a path.
    let out = eval(
        &mut h,
        "const r = []; const look = (o) => { for (let p = o; p && p !== Object.prototype; p = Object.getPrototypeOf(p)) for (const k of Reflect.ownKeys(p)) { try { const v = o[k]; if (typeof v !== 'function') r.push(String(v)); } catch {} } };
         look($('m')); for (const f of $('m').files) look(f); look($('m').files); r.push($('m').outerHTML, $('m').value); for (const [k, v] of new FormData($('fm'))) r.push(k, v.name); return r.join('|')",
    );
    assert!(!out.contains("secret") && !out.contains("home") && !out.contains("Users"), "{out}");
    assert!(out.contains("fakepath") && out.contains("b.txt"), "{out}");
    assert!(h.texts().iter().any(|t| t.contains("3 files")), "{:?}", h.texts());
}

#[test]
fn the_text_of_the_control() {
    let mut h = page(FORM);
    let all = |h: &Harness| h.texts().join("|");
    assert!(all(&h).contains("Choose File| No file chosen|Choose Files| No file chosen"), "{}", all(&h));
    let i = h.id("i");
    h.page.set_picked_files(i, vec![file("report.pdf", "", b"x")]);
    h.settle();
    assert!(all(&h).contains("Choose File| report.pdf"), "{}", all(&h));
    h.page.check_incremental().unwrap();
    // A change of the color makes the styles of the parts again.
    eval(&mut h, "$('i').style.color = 'red'");
    h.settle();
    h.page.check_incremental().unwrap();
}

#[test]
fn the_submission_sends_the_bytes() {
    let mut h = page(FORM);
    let (i, m) = (h.id("i"), h.id("m"));
    h.page.set_picked_files(i, vec![file("a \"b\".txt", "text/plain", b"hello\r\n\0x")]);
    h.page.set_picked_files(m, vec![file("1", "", b"one"), file("2", "image/png", b"two")]);
    h.settle();
    h.click_id("s");
    let requests = h.net.requests();
    assert_eq!(requests.len(), 1);
    let r = &requests[0];
    assert_eq!((r.method.as_str(), r.url.as_str()), ("POST", format!("{ORIGIN}/up").as_str()));
    let body = String::from_utf8_lossy(&r.body);
    let boundary = body.lines().next().unwrap().to_string();
    assert_eq!(
        body,
        format!("{boundary}\r\nContent-Disposition: form-data; name=\"n\"; filename=\"a %22b%22.txt\"\r\nContent-Type: text/plain\r\n\r\nhello\r\n\0x\r\n{boundary}\r\nContent-Disposition: form-data; name=\"m\"; filename=\"1\"\r\nContent-Type: application/octet-stream\r\n\r\none\r\n{boundary}\r\nContent-Disposition: form-data; name=\"m\"; filename=\"2\"\r\nContent-Type: image/png\r\n\r\ntwo\r\n{boundary}--\r\n")
    );
    // The other encodings send the names.
    let mut h = page("<form id=fm action=/get><input type=file id=i name=n><button id=s>s</button></form>");
    let i = h.id("i");
    h.page.set_picked_files(i, vec![file("a.txt", "", b"hello")]);
    h.settle();
    h.click_id("s");
    assert_eq!(h.net.requests()[0].url, format!("{ORIGIN}/get?n=a.txt"));
}

#[test]
fn a_required_control_stops_the_submission() {
    let mut h = page(FORM);
    h.click_id("s");
    assert_eq!(h.net.requests().len(), 0);
    assert!(h.page.take_events().iter().any(|e| matches!(e, PageEvent::ValidationFailed { node, .. } if *node == h.id("i"))));
}

#[test]
fn the_user_closes_the_picker() {
    let mut h = page(FORM);
    let i = h.id("i");
    assert!(h.page.set_picked_files(i, vec![file("a.txt", "", b"hello")]));
    eval(&mut h, "take()");
    assert!(h.page.cancel_picker(i));
    assert_eq!(eval(&mut h, "return [take(), $('i').files.length]"), r#"["cancel,i,true,false",1]"#);
    // An empty list clears the control.
    assert!(h.page.set_picked_files(i, vec![]));
    assert_eq!(eval(&mut h, "return [take(), $('i').files.length]"), r#"["input,i,true,false change,i,true,false",0]"#);
    assert!(h.page.set_picked_files(i, vec![]));
    assert_eq!(eval(&mut h, "const r = take(); $('i').remove(); return r"), "\"\"");
    assert!(!h.page.cancel_picker(i));
    assert!(!h.page.set_picked_files(i, vec![file("a.txt", "", b"hello")]));
}

/// The control of a frame of another origin: the host gives the files to the frame, the page does not see them, and the
/// bytes are in the half of the foreign documents.
#[test]
fn a_frame_of_another_origin() {
    let mut h = common::empty();
    let inner = "<!doctype html><body><input type=file id=i><script>document.onchange = () => parent.postMessage('changed ' + document.getElementById('i').files.length, '*')</script>";
    h.net.respond("GET", "http://a.test/", gloria::host::ScriptedResponse::html("<!doctype html><body style='margin:0'><iframe src='http://b.test/f' style='border:0;display:block'></iframe><script>globalThis.log = []; onmessage = (e) => log.push(e.data)</script>"));
    h.net.respond("GET", "http://b.test/f", gloria::host::ScriptedResponse::html(inner));
    h.page.navigate("http://a.test/");
    h.settle();
    h.page.set_blob_limit(1000);
    h.click(20.0, 18.0);
    let asked = requests(&mut h);
    assert_eq!(asked.len(), 1);
    let node = asked[0].0;
    assert!(!h.page.set_picked_files(node, vec![file("a", "", &[1; 501])]));
    assert!(h.page.set_picked_files(node, vec![file("/x/a", "", &[1; 500])]));
    h.clock.advance(1.0);
    h.settle();
    assert_eq!(h.page.eval_in_frame(0, "document.getElementById('i').files[0].name + document.getElementById('i').files[0].size").unwrap(), "a500");
    assert_eq!(eval(&mut h, "let d; try { d = frames[0].document; } catch (e) { d = e.name; } return [log, d]"), r#"[["changed 1"],"SecurityError"]"#);
    // The host cannot give files to a control whose document went away. The new document has a node with the same id.
    h.page.navigate("http://a.test/");
    h.settle();
    assert!(!h.page.set_picked_files(node, vec![file("a", "", b"")]));
}

#[test]
fn the_bytes_have_a_limit() {
    let mut h = page(FORM);
    h.page.set_blob_limit(100_000);
    let i = h.id("i");
    assert!(!h.page.set_picked_files(i, vec![file("big", "", &vec![7; 100_001])]));
    assert_eq!(eval(&mut h, "return [take(), $('i').files.length]"), r#"["",0]"#);
    // The bytes of the old files come back, and the copies of a form do not take more.
    for _ in 0..20 {
        assert!(h.page.set_picked_files(i, vec![file("big", "", &vec![7; 45_000])]));
        assert_eq!(eval(&mut h, "return new FormData($('fm')).get('n').size + structuredClone($('i').files)[0].size"), "90000");
    }
    let before = h.page.heap_memory().bytes;
    h.page.set_blob_limit(64 << 20);
    assert!(h.page.set_picked_files(i, vec![file("large", "", &vec![7; 20 << 20])]));
    let after = h.page.heap_memory().bytes;
    assert!(after - before < 21 << 20, "the page holds the bytes one time: {before} {after}");
}
