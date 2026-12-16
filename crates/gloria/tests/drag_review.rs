//! The attack tests of an independent review of drag and drop (`input/drag.rs`, `js/drag.rs`, `js/transfer.js`).

mod common;

use common::{empty, harness, Harness, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::input::{DragContent, DropEffect, PickedFile};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

const TOOLS: &str = "<script>const $ = (s) => document.getElementById(s); let log = [];
const take = () => { const l = log; log = []; return l.join(' '); };
// Garbage makes the collector run, and the slots of the nodes that went away get other things.
const collect = () => { for (let i = 0; i < 200; i++) { new ArrayBuffer(1 << 20); for (let j = 0; j < 200; j++) ({ i, j }); } };</script>";

const ZONES: &str = "<div id=src draggable=true>source</div><div id=zone>zone</div><div id=other>other</div>
<script>$('src').addEventListener('dragstart', (e) => e.dataTransfer.setData('text/plain', 'hello'));</script>";

fn page(body: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{TOOLS}<body>{body}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("String((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn press(h: &mut Harness, x: f32, y: f32) {
    h.clock.advance(1000.0);
    h.moved(x, y);
    h.down(x, y);
}

fn drag(h: &mut Harness, from: (f32, f32), to: (f32, f32)) {
    press(h, from.0, from.1);
    h.moved(to.0, to.1);
    h.up(to.0, to.1);
}

fn outside(data: &[(&str, &str)]) -> DragContent {
    DragContent { data: data.iter().map(|(f, t)| (f.to_string(), t.to_string())).collect(), files: Vec::new() }
}

/// A drag from outside is over a frame. The frame then shows a document of another origin: the new document must
/// not get a node of the old one as the related target.
#[test]
fn a_new_document_gets_no_node_of_the_old_one() {
    let mut h = empty();
    h.net.respond("GET", &format!("{A}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{TOOLS}<body><iframe id=f src='{A}/victim' style='display:block;border:0;width:300px;height:60px'></iframe>")));
    h.net.respond("GET", &format!("{A}/victim"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{TOOLS}<body><div id=secret style='height:60px'>the secret</div>")));
    h.net.respond("GET", &format!("{B}/evil"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{TOOLS}<body><div id=evil style='height:60px'>evil</div>
        <script>document.addEventListener('dragenter', (e) => log.push(e.relatedTarget ? e.relatedTarget.textContent : 'none'));</script>")));
    h.page.navigate(&format!("{A}/"));
    h.settle();
    let data = outside(&[("text/plain", "x")]);
    h.page.drag_over(20.0, 10.0, &data);
    h.settle();
    h.page.eval(&format!("$('f').src = '{B}/evil'; 0")).unwrap();
    h.settle();
    h.page.drag_over(20.0, 12.0, &data);
    h.settle();
    assert_eq!(h.page.eval_in_frame(0, "take()").unwrap(), "none");
}

/// The document of the page goes away during a drag from outside: the nodes of the operation are nodes of the old
/// heap.
#[test]
fn the_page_navigates_during_a_drag_from_outside() {
    let many: String = (0..2000).map(|i| format!("<div id=d{i}>x</div>")).collect();
    let mut h = page(&format!("<div style='height:10px'></div>{many}<div id=last style='position:absolute;top:0;width:100px;height:50px'>last</div>"));
    let data = outside(&[("text/plain", "x")]);
    eval(&mut h, "document.addEventListener('dragover', (e) => e.preventDefault())");
    assert_eq!(h.page.drag_over(20.0, 10.0, &data), DropEffect::Copy);
    h.page.load_html(&format!("<!doctype html>{TOOLS}<script>document.addEventListener('dragenter', (e) => log.push(String(e.relatedTarget)))</script><p id=p>next</p>"), &format!("{B}/next"));
    h.page.gc();
    h.settle();
    eval(&mut h, "collect()");
    h.page.drag_over(20.0, 20.0, &data);
    h.settle();
    assert_eq!(eval(&mut h, "return take()"), "null");
    h.page.gc();
}

/// A listener of an event removes the nodes that the operation uses next, and the collector runs.
#[test]
fn a_listener_removes_the_nodes_of_the_operation() {
    // `dragenter` comes before `dragleave` of the old target.
    let mut h = page(ZONES);
    eval(&mut h, "for (const t of ['dragleave', 'dragover']) document.addEventListener(t, (e) => log.push(t));
        $('other').addEventListener('dragenter', () => { $('zone').remove(); collect(); })");
    press(&mut h, 20.0, 10.0);
    h.moved(20.0, 30.0);
    h.moved(20.0, 50.0);
    h.up(20.0, 30.0);
    // `dragstart` removes the editing host that has the selection.
    let mut h = page("<div id=e contenteditable>some text</div><p id=p>p</p>");
    eval(&mut h, "$('e').focus(); getSelection().selectAllChildren($('e')); document.addEventListener('dragstart', (e) => { e.dataTransfer.setData('text/plain', 'x'); const n = $('e').firstChild; $('p').append(n); $('e').remove(); collect(); })");
    h.settle();
    drag(&mut h, (20.0, 10.0), (60.0, 25.0));
    h.page.gc();
    h.click(5.0, 5.0);
    // `beforeinput` of the removal at the source removes the place of the drop.
    for what in ["$('to').remove()", "$('to').textContent = ''", "$('to').innerHTML = '<b>1</b>'", "document.body.textContent = ''", "$('to').removeAttribute('contenteditable')"] {
        let mut h = page("<div id=e contenteditable>some text</div><div id=to contenteditable>target</div><p id=p>p</p>");
        eval(&mut h, &format!("$('e').focus(); getSelection().selectAllChildren($('e')); document.addEventListener('beforeinput', (e) => {{ log.push(e.inputType); {what}; collect(); }}, {{ once: true }})"));
        h.settle();
        drag(&mut h, (20.0, 10.0), (30.0, 30.0));
        assert!(eval(&mut h, "return log.join()").starts_with("deleteByDrag"), "{what}");
        h.page.gc();
        h.click(5.0, 5.0);
    }
}

/// The HTML of a drag goes into an editing host without the things that run code, also from a drag of a script.
#[test]
fn the_html_of_a_drop_runs_no_code() {
    let bad = "<img src=x onerror=\"log.push('bad')\"><script>log.push('bad')</script><a href=\"javascript:log.push('bad')\">l</a><svg onload=\"log.push('bad')\"></svg><iframe srcdoc=x></iframe><b onclick=\"log.push('bad')\">bold</b><style>*{color:red}</style>";
    let mut h = page("<div id=src draggable=true>source</div><div id=to contenteditable>target</div>");
    h.page.drop_content(30.0, 30.0, outside(&[("text/html", bad), ("text/plain", "p")]));
    h.settle();
    let html = eval(&mut h, "return $('to').innerHTML");
    assert!(html.contains("bold") && !["onerror", "script", "onload", "srcdoc", "onclick", "style"].iter().any(|s| html.contains(s)), "{html}");
    let mut h = page("<div id=src draggable=true>source</div><div id=to contenteditable>target</div>");
    eval(&mut h, &format!("$('src').addEventListener('dragstart', (e) => e.dataTransfer.setData('text/html', {bad:?}))").replace("</script>", "<\\/script>"));
    drag(&mut h, (20.0, 10.0), (30.0, 30.0));
    let html = eval(&mut h, "return $('to').innerHTML");
    assert!(html.contains("bold") && !["onerror", "script", "onload", "srcdoc", "onclick", "style"].iter().any(|s| html.contains(s)), "{html}");
    assert_eq!(eval(&mut h, "return take()"), "");
}

/// A script that keeps the objects of an event reads nothing after the event, and nothing in the protected mode.
#[test]
fn the_objects_of_an_event_have_no_data_later() {
    let mut h = page(ZONES);
    eval(&mut h, "globalThis.kept = [];
        const read = (d) => [d.getData('text'), d.files.length, [...d.items].map((i) => [i.kind, i.getAsFile(), i.getAsString((s) => log.push('late ' + s))].join(':')).join(), d.types.join()].join('|');
        globalThis.read = read;
        $('zone').addEventListener('dragover', (e) => { e.preventDefault(); kept.push([e.dataTransfer, e.dataTransfer.items, e.dataTransfer.items[0], e.dataTransfer.files]); log.push(read(e.dataTransfer)); });
        $('zone').addEventListener('drop', (e) => { e.preventDefault(); kept.push([e.dataTransfer, e.dataTransfer.items, e.dataTransfer.items[0], e.dataTransfer.files]); e.dataTransfer.setData('text', 'changed'); log.push(e.dataTransfer.getData('text')); throw 1; });");
    press(&mut h, 20.0, 10.0);
    h.moved(20.0, 30.0);
    let over = eval(&mut h, "return take()");
    assert!(!over.contains("hello"), "{over}");
    h.up(20.0, 30.0);
    h.clock.advance(10.0);
    h.settle();
    let out = eval(&mut h, "return take() + '#' + kept.map(([d, l, i, f]) => [read(d), l.length, i.kind, i.type, i.getAsFile(), l.add('x', 'a/b')].join('/')).join('#')");
    assert!(out.starts_with("hello#"), "{out}");
    assert!(!out["hello#".len()..].contains("hello") && !out.contains("late"), "{out}");
}

/// A listener of each event navigates, changes the selection, and removes everything.
#[test]
fn a_listener_of_each_event_changes_the_document() {
    for kind in ["dragstart", "drag", "dragenter", "dragover", "dragleave", "drop", "dragend", "pointercancel", "mousedown"] {
        for what in ["document.body.textContent = ''; collect()", "location.href = '/next'", "getSelection().removeAllRanges(); $('to') && $('to').remove(); collect()", "document.open(); document.write('x'); document.close(); collect()", "e.target.remove && e.target.remove(); collect()"] {
            let mut h = page("<div id=e contenteditable>some text</div><div id=to contenteditable>target</div><p id=p>p</p><input id=i value=input>");
            eval(&mut h, &format!("$('e').focus(); getSelection().selectAllChildren($('e')); addEventListener('{kind}', (e) => {{ {what} }}, true)"));
            h.settle();
            press(&mut h, 20.0, 10.0);
            for (x, y) in [(30.0, 30.0), (30.0, 10.0), (20.0, 70.0), (30.0, 30.0)] {
                h.moved(x, y);
            }
            h.up(30.0, 30.0);
            h.page.gc();
            h.click(5.0, 5.0);
            h.page.drop_content(30.0, 30.0, DragContent { data: vec![("text/plain".into(), "x".into())], files: vec![PickedFile::default()] });
            h.page.gc();
            h.settle();
        }
    }
}

/// A drop from outside is no action of the user in the document, so a script cannot open a picker after it.
#[test]
fn a_drop_from_outside_gives_no_activation() {
    let mut h = page("<input type=file id=f><div id=z>zone</div>");
    eval(&mut h, "$('z').ondragover = (e) => e.preventDefault(); $('z').ondrop = (e) => { e.preventDefault(); $('f').click(); }");
    let r = h.rect("z");
    h.page.drop_content(r.x + 5.0, r.y + 5.0, outside(&[("text/plain", "x")]));
    h.settle();
    assert!(!h.page.take_events().iter().any(|e| matches!(e, gloria::navigate::PageEvent::PickerRequested { .. })));
}

/// A drop into a text control keeps the rules of the control, as a paste does.
#[test]
fn a_drop_into_a_control_keeps_its_rules() {
    let mut h = page("<input id=a maxlength=4><input id=p type=password><input id=r readonly><input id=d disabled><textarea id=t></textarea><input id=n type=number><input id=c type=checkbox>");
    for (id, want) in [("a", "xyab"), ("p", "xyabcd"), ("r", ""), ("d", ""), ("t", "xy\nab\ncd"), ("n", ""), ("c", "on")] {
        let r = h.rect(id);
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let data = outside(&[("text/plain", "xy\r\nab\rcd\0")]);
        h.page.drag_over(x, y, &data);
        h.page.drop_content(x, y, data);
        let got = eval(&mut h, &format!("return $('{id}').value")).replace('\0', "");
        assert_eq!(got, want, "{id}");
    }
}

/// The text of a password control does not go out with a drag.
#[test]
fn the_text_of_a_password_control_stays() {
    let mut h = page("<input id=p type=password value='the secret'><textarea id=t style='width:200px;height:60px'></textarea>
        <script>document.addEventListener('dragstart', (e) => log.push('start:' + e.dataTransfer.getData('text/plain')));</script>");
    eval(&mut h, "$('p').focus(); $('p').select()");
    let (p, t) = (h.rect("p"), h.rect("t"));
    drag(&mut h, (p.x + 8.0, p.y + p.height / 2.0), (t.x + 20.0, t.y + 20.0));
    h.settle();
    assert_eq!(eval(&mut h, "return take() + '|' + $('t').value"), "|");
}

/// A listener freezes the list of the items: the object has no data after the event, and the drag comes to its end.
#[test]
fn a_frozen_list_does_not_stop_the_end() {
    let mut h = page(&format!("{ZONES}<script>for (const t of ['dragstart', 'dragover', 'drop', 'dragend']) document.addEventListener(t, (e) => {{ log.push(t); globalThis.dt = e.dataTransfer; Object.freeze(dt.items); e.preventDefault(); }});
        $('src').ondragstart = (e) => e.stopPropagation();</script>"));
    let (s, z) = (h.rect("src"), h.rect("zone"));
    drag(&mut h, (s.x + 5.0, s.y + 5.0), (z.x + 5.0, z.y + 5.0));
    h.settle();
    assert_eq!(eval(&mut h, "return take()"), "dragover drop dragend");
    let data = outside(&[("text/plain", "secret")]);
    h.page.drag_over(z.x + 5.0, z.y + 5.0, &data);
    h.page.drop_content(z.x + 5.0, z.y + 5.0, data);
    assert_eq!(eval(&mut h, "return take() + '|' + dt.getData('text') + dt.items.length + dt.types.length + (dt.items[0]?.type ?? '')"), "dragover dragover drop|00");
    assert_eq!(h.page.take_log().iter().filter(|l| l.text.contains("Uncaught")).count(), 0);
}

/// A drop replaces the files of a file control. The list that a script read before does not keep the old bytes.
#[test]
fn a_drop_gives_the_old_files_back() {
    let mut h = page(&format!("{ZONES}<input type=file id=i>"));
    h.page.set_blob_limit(1 << 20);
    let r = h.rect("i");
    let file = |name: &str, size: usize| DragContent { data: Vec::new(), files: vec![PickedFile { name: name.into(), bytes: vec![1; size], ..Default::default() }] };
    assert_eq!(h.page.drop_content(r.x + 5.0, r.y + 5.0, file("a", 700 << 10)), DropEffect::Copy);
    assert_eq!(eval(&mut h, "return $('i').files[0].name"), "a");
    assert_eq!(h.page.drop_content(r.x + 5.0, r.y + 5.0, file("b", 1)), DropEffect::Copy);
    h.page.gc();
    assert_eq!(eval(&mut h, "try { return new Blob([new Uint8Array(700 << 10)]).size } catch (e) { return e.name }"), (700 << 10).to_string());
    assert_eq!(eval(&mut h, "return $('i').files[0].name"), "b");
}
