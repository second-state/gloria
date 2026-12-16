//! Drag and drop (HTML Standard, section 6.11): the events, the data, the default drags and drops, the drops from
//! outside of the page, and the frames. The order of the events and the data are the ones of Chrome 159 (a run over
//! the DevTools protocol), with the differences that docs/browser-design.md, section 7, "Drag and drop", names.
//!
//! A character is 10px wide and a line is 20px high (`common`).

mod common;

use common::{empty, harness, Harness, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::input::{DragContent, DropEffect, PickedFile};
use gloria::page::{InputEvent, Modifiers};

const A: &str = "http://a.test";
const B: &str = "http://b.test";

const TOOLS: &str = "<style>div,input,textarea,a,img{display:block;width:300px;height:20px;overflow:hidden}</style><script>
const $ = (s) => document.getElementById(s); globalThis.log = [];
const name = (n) => n.id || n.nodeName;
const data = (t) => t ? `[${t.dropEffect},${t.effectAllowed},${t.types.join('+')}]` : '';
for (const t of ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'pointercancel', 'click', 'selectstart', 'dragstart', 'drag', 'dragenter', 'dragover', 'dragleave', 'drop', 'dragend', 'beforeinput', 'input', 'change'])
  document.addEventListener(t, (e) => log.push(t + '@' + name(e.target) + (e.relatedTarget ? '<' + name(e.relatedTarget) : '') + data(e.dataTransfer) + (e.inputType ? ':' + e.inputType + ':' + e.data : '')));
const take = () => { const l = log; log = []; return l; };
</script>";

fn page(body: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{TOOLS}<body>{body}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("(() => {{ const v = (() => {{ {code} }})(); return Array.isArray(v) ? v.join('\\n') : String(v); }})()")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

fn taken(h: &mut Harness) -> String {
    eval(h, "return take()")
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

/// A source at 0, a zone at 20, an element that is no zone at 40.
const ZONES: &str = "<div id=src draggable=true>source</div><div id=zone>zone</div><div id=no>no zone</div><script>
$('src').addEventListener('dragstart', (e) => { e.dataTransfer.setData('text/plain', 'hello'); e.dataTransfer.setData('X/Y', 'z'); globalThis.kept = e.dataTransfer; });
$('zone').addEventListener('dragover', (e) => e.preventDefault());
$('zone').addEventListener('drop', (e) => { e.preventDefault(); const d = e.dataTransfer; log.push(['data', d.getData('text'), d.getData('x/y'), [...d.items].map((i) => i.kind + i.type)].join(' ')); });</script>";

#[test]
fn the_order_of_the_events() {
    let mut h = page(ZONES);
    press(&mut h, 20.0, 10.0);
    h.moved(22.0, 11.0);
    assert_eq!(taken(&mut h), "pointerdown@src\nmousedown@src");
    h.moved(30.0, 12.0);
    let first = "dragstart@src[none,uninitialized,text/plain+x/y]\npointercancel@src\ndrag@src[none,uninitialized,text/plain+x/y]\ndragenter@src[copy,all,text/plain+x/y]\ndragover@src[copy,all,text/plain+x/y]";
    assert_eq!(taken(&mut h), first);
    h.moved(40.0, 30.0);
    assert_eq!(
        taken(&mut h),
        "drag@src[none,uninitialized,text/plain+x/y]\ndragenter@zone<src[copy,all,text/plain+x/y]\ndragleave@src<zone[none,all,text/plain+x/y]\ndragover@zone[copy,all,text/plain+x/y]"
    );
    // A still pointer gives an event after a time.
    h.clock.advance(400.0);
    h.settle();
    assert_eq!(taken(&mut h), "drag@src[none,uninitialized,text/plain+x/y]\ndragover@zone[copy,all,text/plain+x/y]");
    h.up(40.0, 30.0);
    assert_eq!(
        taken(&mut h),
        "data hello z stringtext/plain,stringx/y\ndrop@zone[copy,all,text/plain+x/y]\ndragend@src[copy,uninitialized,text/plain+x/y]"
    );
    // The objects of the events have no data after the dispatch.
    assert_eq!(eval(&mut h, "return kept.getData('text') + kept.types.length + kept.items.length + kept.files.length"), "000");
    // The page gets the events of the mouse again.
    h.click(5.0, 50.0);
    assert!(taken(&mut h).contains("click@no"));
}

#[test]
fn a_place_that_takes_no_drop() {
    let mut h = page(ZONES);
    press(&mut h, 20.0, 10.0);
    h.moved(20.0, 50.0);
    taken(&mut h);
    h.up(20.0, 50.0);
    assert_eq!(taken(&mut h), "dragleave@no[none,all,text/plain+x/y]\ndragend@src[none,uninitialized,text/plain+x/y]");
    // The Escape key ends the operation, and the release then does nothing.
    press(&mut h, 20.0, 10.0);
    h.moved(20.0, 30.0);
    taken(&mut h);
    h.key("Escape");
    assert_eq!(taken(&mut h), "dragleave@zone[none,all,text/plain+x/y]\ndragend@src[none,uninitialized,text/plain+x/y]");
    h.up(20.0, 30.0);
    assert!(!taken(&mut h).contains("drop"));
}

#[test]
fn a_listener_stops_the_drag() {
    let mut h = page(ZONES);
    eval(&mut h, "$('src').addEventListener('dragstart', (e) => e.preventDefault(), { once: true })");
    drag(&mut h, (20.0, 10.0), (20.0, 30.0));
    assert_eq!(taken(&mut h), "pointerdown@src\nmousedown@src\ndragstart@src[none,uninitialized,text/plain+x/y]\npointerup@zone\nmouseup@zone\nclick@BODY");
    // A canceled `mousedown` starts no drag.
    eval(&mut h, "$('src').addEventListener('mousedown', (e) => e.preventDefault(), { once: true })");
    drag(&mut h, (20.0, 10.0), (20.0, 30.0));
    assert!(!taken(&mut h).contains("drag"));
    // `draggable=false` on the element, and an element without the attribute.
    eval(&mut h, "$('src').draggable = false");
    drag(&mut h, (20.0, 10.0), (20.0, 50.0));
    assert!(!taken(&mut h).contains("drag"));
}

#[test]
fn the_effects() {
    let mut h = page(ZONES);
    let run = |h: &mut Harness, allowed: &str, wanted: &str| {
        eval(h, &format!("$('src').addEventListener('dragstart', (e) => {{ e.dataTransfer.effectAllowed = '{allowed}'; }}, {{ once: true }}); $('zone').ondragover = (e) => {{ log.push('over ' + e.dataTransfer.dropEffect + ' ' + e.dataTransfer.effectAllowed); {wanted} }}"));
        taken(h);
        drag(h, (20.0, 10.0), (20.0, 30.0));
        eval(h, "return take().filter((l) => /^over|^drop|^dragend/.test(l)).map((l) => l.split(',')[0]).join(' ')")
    };
    assert_eq!(run(&mut h, "move", ""), "over move move drop@zone[move dragend@src[move");
    assert_eq!(run(&mut h, "copyLink", "e.dataTransfer.dropEffect = 'link'"), "over copy copyLink drop@zone[link dragend@src[link");
    assert_eq!(run(&mut h, "linkMove", "e.dataTransfer.dropEffect = 'copy'"), "over link linkMove dragend@src[none");
    assert_eq!(run(&mut h, "none", "e.dataTransfer.dropEffect = 'copy'"), "over none none dragend@src[none");
    assert_eq!(run(&mut h, "bad", "e.dataTransfer.dropEffect = 'move'; e.dataTransfer.effectAllowed = 'copy'"), "over copy all drop@zone[move dragend@src[move");
}

#[test]
fn the_protected_data() {
    let mut h = page(ZONES);
    eval(
        &mut h,
        "for (const t of ['drag', 'dragenter', 'dragover', 'dragleave', 'dragend']) document.addEventListener(t, (e) => { const d = e.dataTransfer; d.setData('a/b', 'x'); d.clearData();
            let error; try { d.items.remove(0); } catch (x) { error = x.name; } d.items[0].getAsString((v) => log.push('LEAK ' + v));
            globalThis.seen = [d.getData('text'), d.items.length, d.items[0].kind, d.items[0].type, d.items[0].getAsFile(), d.items.add('x', 'q/r'), d.files.length, error, d.types.join('+')].join('|'); globalThis.all ??= new Set(); all.add(seen); })",
    );
    drag(&mut h, (20.0, 10.0), (20.0, 30.0));
    h.clock.advance(10.0);
    h.settle();
    assert_eq!(eval(&mut h, "return [...all]"), "|2|string|text/plain|||0|InvalidStateError|text/plain+x/y");
    assert!(!taken(&mut h).contains("LEAK"));
}

#[test]
fn the_items() {
    let mut h = page("");
    assert_eq!(
        eval(
            &mut h,
            "const d = new DataTransfer(), r = []; const f = new File(['abc'], 'a.txt', { type: 'text/plain' });
             r.push(d.items === d.items, d.items.length, d.items.add('one', 'Text/Plain').type, d.getData('TEXT'), d.items.add(f).kind, d.types.join(), d.files.length, d.files[0] === f, d.files === d.files, d.items[1].getAsFile() === f, d.items[2]);
             try { d.items.add('two', 'text/plain'); } catch (e) { r.push(e.name); } try { d.items.add('x'); } catch (e) { r.push(e.name); } try { new DataTransferItem(); } catch (e) { r.push(e.name); } try { new DataTransferItemList(); } catch (e) { r.push(e.name); }
             d.setData('URL', '# note\\r\\nhttp://x.test/\\r\\nhttp://y.test/'); r.push(d.getData('url'), d.getData('text/uri-list').length);
             const gone = d.items[0]; d.items.remove(0); r.push(gone.kind === '', d.items.length, 2 in d.items, d.types.join()); d.clearData(); r.push(d.types.join()); d.items.clear(); r.push(d.items.length, Object.keys(d.items).length);
             try { d.setDragImage({}, 0, 0); } catch (e) { r.push(e.name); } r.push(d.setDragImage(document.body, 1, 1)); const e = new DragEvent('drop', { dataTransfer: d, clientX: 5 }); r.push(e.dataTransfer === d, e.clientX, e instanceof MouseEvent, new DragEvent('x').dataTransfer);
             try { new DragEvent('x', { dataTransfer: {} }); } catch (e) { r.push(e.name); } return r.join('|')"
        ),
        "true|0|text/plain|one|file|text/plain,Files|1|true|true|true||NotSupportedError|TypeError|TypeError|TypeError|http://x.test/|38|true|2|false|text/uri-list,Files|Files|0|0|TypeError||true|5|true||TypeError"
    );
    assert_eq!(eval(&mut h, "const d = new DataTransfer(); d.setData('text', 'later'); d.items[0].getAsString((v) => log.push(v)); return log.length"), "0");
    h.clock.advance(5.0);
    h.settle();
    assert_eq!(taken(&mut h), "later");
    // The files of a script go into a file control.
    assert_eq!(eval(&mut h, "const d = new DataTransfer(); d.items.add(new File(['abc'], 'a.txt')); const i = document.createElement('input'); i.type = 'file'; i.files = d.files; return i.files.length + i.value"), "1C:\\fakepath\\a.txt");
}

#[test]
fn the_draggable_property() {
    let mut h = page("<a id=l href=x>l</a><a id=n>n</a><img id=i src=x><img id=j><p id=p draggable=TRUE></p><a id=k href=x draggable=false>k</a><p id=q draggable>q</p>");
    assert_eq!(eval(&mut h, "$('n').draggable = true; return ['l', 'n', 'i', 'j', 'p', 'k', 'q'].map((i) => $(i).draggable).join() + $('n').getAttribute('draggable')"), "true,true,true,false,true,false,falsetrue");
}

const LINK: &str = "<a id=link href='/p?q=1&r'>The <b>link</b></a><input id=inp value=abcdef><div id=ed contenteditable>edit this</div><div id=text>some text here</div><img id=img src=/i.png alt='a \"b\"'>";

#[test]
fn a_drag_of_a_link_and_of_an_image() {
    let mut h = page(LINK);
    eval(&mut h, "document.addEventListener('dragstart', (e) => log.push(...['text/plain', 'text/uri-list', 'text/html'].map((t) => e.dataTransfer.getData(t))))");
    press(&mut h, 20.0, 10.0);
    // A click on a link can move more than other presses.
    h.moved(50.0, 10.0);
    assert!(!taken(&mut h).contains("dragstart"));
    h.moved(70.0, 10.0);
    h.moved(22.0, 30.0);
    h.up(22.0, 30.0);
    let log = taken(&mut h);
    assert!(log.contains("dragstart@link[none,uninitialized,text/uri-list+text/plain+text/html]\nhttp://portal.test/p?q=1&r\nhttp://portal.test/p?q=1&r\n<a href=\"http://portal.test/p?q=1&amp;r\">The <b>link</b></a>"), "{log}");
    assert!(log.ends_with("drop@inp[copy,all,text/uri-list+text/plain+text/html]\nbeforeinput@inp:insertFromDrop:http://portal.test/p?q=1&r\ninput@inp:insertFromDrop:http://portal.test/p?q=1&r\ndragend@link[copy,uninitialized,text/uri-list+text/plain+text/html]"), "{log}");
    assert_eq!(h.marked("inp"), "ab[http://portal.test/p?q=1&r]cdef");
    drag(&mut h, (20.0, 90.0), (20.0, 70.0));
    let log = taken(&mut h);
    assert!(log.contains("dragstart@img[none,uninitialized,text/uri-list+text/html]\n\nhttp://portal.test/i.png\n<img src=\"http://portal.test/i.png\" alt=\"a &quot;b&quot;\">"), "{log}");
    // A link in an editing host is text.
    eval(&mut h, "$('ed').innerHTML = '<a href=x onclick=\"return false\">edit this</a>'");
    drag(&mut h, (20.0, 50.0), (80.0, 50.0));
    assert!(!taken(&mut h).contains("dragstart"));
}

#[test]
fn a_drag_of_the_selection() {
    let mut h = page(LINK);
    let select = "getSelection().setBaseAndExtent($('text').firstChild, 5, $('text').firstChild, 9)";
    // A press on the selection keeps it, and a click removes it.
    eval(&mut h, select);
    press(&mut h, 60.0, 70.0);
    assert_eq!(eval(&mut h, "return [...take(), getSelection()]"), "pointerdown@text\nmousedown@text\ntext");
    h.up(60.0, 70.0);
    assert_eq!(eval(&mut h, "return [...take(), getSelection().isCollapsed]"), "pointerup@text\nmouseup@text\nclick@text\ntrue");
    // The text goes into the editing host as a copy: the page cannot change its source.
    eval(&mut h, select);
    press(&mut h, 60.0, 70.0);
    h.moved(50.0, 50.0);
    h.up(50.0, 50.0);
    let log = taken(&mut h);
    assert!(log.contains("dragstart@#text[none,uninitialized,text/html+text/plain]"), "{log}");
    assert!(
        log.ends_with("drop@ed[copy,all,text/html+text/plain]\nbeforeinput@ed[none,none,text/plain+text/html]:insertFromDrop:null\ninput@ed[none,none,text/plain+text/html]:insertFromDrop:null\ndragend@#text[copy,uninitialized,text/html+text/plain]"),
        "{log}"
    );
    assert_eq!(eval(&mut h, "return [$('ed').textContent, $('text').textContent, getSelection(), document.activeElement.id]"), "edit textthis\nsome text here\ntext\ned");
    // A press outside of the selection starts a new one.
    h.up(0.0, 0.0);
    drag(&mut h, (0.0, 70.0), (40.0, 70.0));
    assert_eq!(eval(&mut h, "return String(getSelection()) + take().some((l) => l.startsWith('drag'))"), "somefalse");
}

#[test]
fn a_drag_moves_text_in_an_editing_host() {
    let mut h = page(LINK);
    eval(&mut h, "$('ed').focus(); getSelection().setBaseAndExtent($('ed').firstChild, 0, $('ed').firstChild, 5)");
    press(&mut h, 20.0, 50.0);
    // A drop on the selection does nothing.
    h.moved(30.0, 50.0);
    h.moved(40.0, 50.0);
    taken(&mut h);
    h.moved(88.0, 50.0);
    h.up(88.0, 50.0);
    let log = taken(&mut h);
    let edits: Vec<&str> = log.lines().filter(|l| !l.starts_with("drag@") && !l.starts_with("dragover")).collect();
    assert_eq!(
        edits.join("\n"),
        "drop@ed[move,all,text/html+text/plain]\nbeforeinput@ed:deleteByDrag:null\ninput@ed:deleteByDrag:null\nbeforeinput@ed[none,none,text/plain+text/html]:insertFromDrop:null\ninput@ed[none,none,text/plain+text/html]:insertFromDrop:null\ndragend@#text[move,uninitialized,text/html+text/plain]"
    );
    let text = eval(&mut h, "return $('ed').textContent.replace(/\\xa0/g, ' ') + '|' + getSelection()");
    assert!(text.starts_with("thisedit"), "{text}");
    // Undo takes back the two edits.
    h.key("Ctrl+z");
    h.key("Ctrl+z");
    assert_eq!(eval(&mut h, "return $('ed').textContent"), "edit this");
    h.page.check_incremental().unwrap();
}

#[test]
fn a_drag_moves_text_of_a_control() {
    let mut h = page(LINK);
    h.set_marked("inp", "a[bc]def");
    press(&mut h, 20.0, 30.0);
    assert_eq!(h.marked("inp"), "a[bc]def");
    h.up(20.0, 30.0);
    assert_eq!(h.marked("inp"), "ab|cdef");
    h.set_marked("inp", "a[bc]def");
    taken(&mut h);
    drag(&mut h, (20.0, 30.0), (52.0, 30.0));
    let log = taken(&mut h);
    assert!(
        log.ends_with("drop@inp[move,all,text/plain]\nbeforeinput@inp:deleteByDrag:null\ninput@inp:deleteByDrag:null\nbeforeinput@inp:insertFromDrop:bc\ninput@inp:insertFromDrop:bc\ndragend@inp[move,uninitialized,text/plain]"),
        "{log}"
    );
    assert_eq!(h.marked("inp"), "ade[bc]f");
    // The Alt key copies.
    h.page.set_modifiers(Modifiers { alt: true, ..Default::default() });
    drag(&mut h, (40.0, 30.0), (1.0, 30.0));
    assert_eq!(h.marked("inp"), "[bc]adebcf");
    h.page.set_modifiers(Modifiers::default());
    // Into the editing host: the control loses the text, and it gets its `change` event.
    h.set_marked("inp", "a[bc]def");
    taken(&mut h);
    drag(&mut h, (20.0, 30.0), (88.0, 50.0));
    assert_eq!(h.value("inp"), "adef");
    assert_eq!(eval(&mut h, "return $('ed').textContent + take().includes('change@inp') + document.activeElement.id"), "edit thisbctrueed");
    // A listener that cancels `deleteByDrag` keeps the text.
    h.set_marked("inp", "a[bc]def");
    eval(&mut h, "$('inp').addEventListener('beforeinput', (e) => e.preventDefault(), { once: true })");
    drag(&mut h, (20.0, 30.0), (52.0, 30.0));
    assert_eq!(h.marked("inp"), "abcde[bc]f");
    // A control that the user cannot change takes no drop. The text of a password field is not draggable.
    eval(&mut h, "$('ed').remove(); $('text').remove(); const r = document.createElement('input'); r.id = 'ro'; r.readOnly = true; $('inp').after(r); $('inp').type = 'password'");
    h.set_marked("inp", "a[bc]def");
    taken(&mut h);
    drag(&mut h, (20.0, 30.0), (20.0, 50.0));
    assert!(!taken(&mut h).contains("drag"));
    eval(&mut h, "$('inp').type = 'text'");
    h.set_marked("inp", "a[bc]def");
    taken(&mut h);
    drag(&mut h, (20.0, 30.0), (20.0, 50.0));
    assert!(taken(&mut h).ends_with("dragleave@ro[none,all,text/plain]\ndragend@inp[none,uninitialized,text/plain]"));
    assert_eq!(h.value("inp"), "abcdef");
}

fn outside(data: &[(&str, &str)], files: &[(&str, &[u8])]) -> DragContent {
    DragContent {
        data: data.iter().map(|(f, t)| (f.to_string(), t.to_string())).collect(),
        files: files.iter().map(|(n, b)| PickedFile { name: n.to_string(), mime_type: "text/plain".into(), last_modified: 5.0, bytes: b.to_vec() }).collect(),
    }
}

#[test]
fn a_drop_of_files_from_outside() {
    let mut h = page(&format!("{ZONES}<input type=file id=one><input type=file id=many multiple>"));
    eval(&mut h, "$('zone').addEventListener('drop', (e) => { for (const f of e.dataTransfer.files) { log.push([f.name, f.size, f.lastModified, e.dataTransfer.items[0].getAsFile().name].join()); f.text().then((t) => log.push(t)); } })");
    let files = outside(&[], &[("/secret/a.txt", b"hello")]);
    let offer = DragContent { files: vec![PickedFile { mime_type: "text/plain".into(), ..Default::default() }], ..Default::default() };
    assert_eq!(h.page.drag_over(20.0, 50.0, &offer), DropEffect::None);
    assert_eq!(h.page.drag_over(20.0, 30.0, &offer), DropEffect::Copy);
    assert_eq!(taken(&mut h), "dragenter@no[copy,all,Files]\ndragover@no[copy,all,Files]\ndragenter@zone<no[copy,all,Files]\ndragleave@no<zone[none,all,Files]\ndragover@zone[copy,all,Files]");
    h.page.drag_leave();
    assert_eq!(taken(&mut h), "dragleave@zone[none,all,Files]");
    assert_eq!(h.page.drop_content(20.0, 30.0, files.clone()), DropEffect::Copy);
    h.settle();
    assert_eq!(taken(&mut h), "dragenter@zone[copy,all,Files]\ndragover@zone[copy,all,Files]\ndata   filetext/plain\na.txt,5,5,a.txt\nhello\ndrop@zone[copy,all,Files]");
    // A file control takes the files without a listener.
    assert_eq!(h.page.drop_content(5.0, 70.0, outside(&[], &[("a", b"1"), ("b", b"2")])), DropEffect::None);
    assert_eq!(h.page.drop_content(5.0, 70.0, files.clone()), DropEffect::Copy);
    assert_eq!(h.page.drop_content(5.0, 90.0, outside(&[], &[("a", b"1"), ("b", b"2")])), DropEffect::Copy);
    assert_eq!(eval(&mut h, "return [$('one').value, $('many').files.length, take().filter((l) => /input|change/.test(l))]"), "C:\\fakepath\\a.txt\n2\ninput@one,change@one,input@many,change@many");
    // The page does not go to a dropped file or URL.
    assert_eq!(h.page.drop_content(5.0, 200.0, files), DropEffect::None);
    assert_eq!(h.page.drop_content(5.0, 50.0, outside(&[("text/uri-list", "http://x.test/")], &[])), DropEffect::None);
    assert!(h.net.requests().is_empty());
    // The bytes have the limit of the Blob objects.
    h.page.set_blob_limit(10);
    assert_eq!(h.page.drop_content(20.0, 30.0, outside(&[], &[("a", &[0; 11])])), DropEffect::None);
}

#[test]
fn a_drop_of_text_from_outside() {
    let mut h = page(LINK);
    assert_eq!(h.page.drop_content(20.0, 30.0, outside(&[("text/plain", "X\nY")], &[])), DropEffect::Copy);
    assert_eq!(h.marked("inp"), "ab[XY]cdef");
    assert_eq!(h.page.drop_content(40.0, 50.0, outside(&[("text/html", "<b onclick=alert(1)>B</b><script>bad()</script>"), ("text/plain", "B")], &[])), DropEffect::Copy);
    h.settle();
    let html = eval(&mut h, "return $('ed').innerHTML");
    assert!(html.contains("B</") && !html.contains("onclick") && !html.contains("script"), "{html}");
    assert_eq!(h.page.drop_content(20.0, 70.0, outside(&[("text/plain", "X")], &[])), DropEffect::None);
    // A text control takes no HTML without text, and a URL is text.
    assert_eq!(h.page.drop_content(20.0, 30.0, outside(&[("text/html", "<b>B</b>")], &[])), DropEffect::None);
    assert_eq!(h.page.drop_content(0.0, 30.0, outside(&[("text/uri-list", "#c\r\nhttp://x.test/")], &[])), DropEffect::Copy);
    assert_eq!(h.marked("inp"), "[http://x.test/]abXYcdef");
}

#[test]
fn files_of_a_script() {
    let mut h = page(ZONES);
    eval(&mut h, "$('src').addEventListener('dragstart', (e) => { e.dataTransfer.items.clear(); e.dataTransfer.items.add(new File(['abc'], 'made.txt', { type: 'a/b', lastModified: 7 })); }); $('zone').addEventListener('drop', (e) => { const f = e.dataTransfer.files[0]; log.push([f.name, f.type, f.size, f.lastModified].join()); f.text().then((t) => log.push(t)); })");
    drag(&mut h, (20.0, 10.0), (20.0, 30.0));
    let log = taken(&mut h);
    assert!(log.contains("made.txt,a/b,3,7") && log.contains("\nabc"), "{log}");
}

// ---- Frames ----

fn frames(inner_b: &str) -> Harness {
    let mut h = empty();
    let doc = |body: &str| ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{TOOLS}<style>iframe{{display:block;border:0;width:300px;height:60px}}</style><body>{body}"));
    h.net.respond("GET", &format!("{A}/"), doc(&format!("{ZONES}<iframe src='{A}/same'></iframe><iframe src='{B}/other'></iframe>")));
    h.net.respond("GET", &format!("{A}/same"), doc(ZONES));
    h.net.respond("GET", &format!("{B}/other"), doc(inner_b));
    h.page.navigate(&format!("{A}/"));
    h.settle();
    h
}

fn in_frame(h: &mut Harness, i: usize) -> String {
    h.page.eval_in_frame(i, "take().join('\\n')").unwrap()
}

#[test]
fn a_drag_goes_into_a_frame_of_the_same_origin() {
    let mut h = frames(ZONES);
    drag(&mut h, (20.0, 10.0), (20.0, 90.0));
    assert_eq!(
        in_frame(&mut h, 0),
        "dragenter@zone[copy,all,text/plain+x/y]\ndragover@zone[copy,all,text/plain+x/y]\ndata hello z stringtext/plain,stringx/y\ndrop@zone[copy,all,text/plain+x/y]"
    );
    assert!(taken(&mut h).ends_with("dragend@src[copy,uninitialized,text/plain+x/y]"));
    // From the frame into the page: the place of the events is in the viewport of each document.
    eval(&mut h, "$('zone').addEventListener('drop', (e) => log.push(e.clientX + ',' + e.clientY))");
    h.page.eval_in_frame(0, "$('src').addEventListener('dragend', (e) => log.push(e.clientX + ',' + e.clientY)); 0").unwrap();
    drag(&mut h, (20.0, 70.0), (25.0, 30.0));
    assert!(taken(&mut h).contains("data hello z stringtext/plain,stringx/y\n25,30\ndrop@zone"));
    assert!(in_frame(&mut h, 0).contains("\n25,-30\ndragend@src[copy"));
}

/// A drag of the user does not take the data of one origin to another origin, and the other document does not see
/// that a drag goes over it.
#[test]
fn a_drag_does_not_go_to_another_origin() {
    let mut h = frames(&format!("{ZONES}<script>onmessage = null</script>"));
    drag(&mut h, (20.0, 10.0), (20.0, 150.0));
    assert_eq!(in_frame(&mut h, 1), "");
    assert!(taken(&mut h).ends_with("dragend@src[none,uninitialized,text/plain+x/y]"));
    // The other direction, and the frame of the page that has the same origin as the page.
    drag(&mut h, (20.0, 130.0), (20.0, 30.0));
    assert!(!taken(&mut h).contains("drag"));
    drag(&mut h, (20.0, 130.0), (20.0, 90.0));
    assert!(!in_frame(&mut h, 0).contains("drag"));
    assert!(in_frame(&mut h, 1).ends_with("dragend@src[none,uninitialized,text/plain+x/y]"));
    // A drop from outside goes to the document at the point only.
    assert_eq!(h.page.drop_content(20.0, 150.0, outside(&[("text/plain", "T")], &[])), DropEffect::Copy);
    assert!(in_frame(&mut h, 1).contains("data T"));
    assert_eq!(taken(&mut h), "");
}

#[test]
fn a_sandbox_gives_a_frame_its_own_origin() {
    let mut h = frames("");
    eval(&mut h, "const f = document.querySelector('iframe'); f.sandbox = 'allow-scripts'; f.src = '/same?2'");
    h.net.respond("GET", &format!("{A}/same?2"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{TOOLS}<body>{ZONES}")));
    h.settle();
    drag(&mut h, (20.0, 10.0), (20.0, 90.0));
    assert_eq!(in_frame(&mut h, 0), "");
}

// ---- Documents and nodes that go away ----

#[test]
fn the_source_or_the_target_goes_away() {
    let mut h = page(ZONES);
    eval(&mut h, "$('zone').addEventListener('dragover', () => $('src').remove(), { once: true })");
    drag(&mut h, (20.0, 10.0), (20.0, 30.0));
    let log = taken(&mut h);
    assert!(!log.contains("dragend"), "{log}");
    // The zone moved up, and the source is gone: the page works on.
    h.page.gc();
    h.click(5.0, 5.0);
    assert!(taken(&mut h).contains("click@"));
    let mut h = page(ZONES);
    eval(&mut h, "$('zone').addEventListener('dragover', (e) => e.target.remove())");
    drag(&mut h, (20.0, 10.0), (20.0, 30.0));
    assert!(taken(&mut h).ends_with("dragend@src[none,uninitialized,text/plain+x/y]"));
    // A navigation ends the operation.
    let mut h = page(ZONES);
    press(&mut h, 20.0, 10.0);
    h.moved(20.0, 30.0);
    h.page.load_html(&format!("<!doctype html>{PLAIN}{TOOLS}<body>{ZONES}"), &format!("{A}/next"));
    h.settle();
    h.page.handle_event(InputEvent::PointerUp { x: 20.0, y: 30.0, button: gloria::page::PointerButton::Primary });
    assert_eq!(taken(&mut h), "");
    h.click(5.0, 50.0);
    assert!(taken(&mut h).contains("click@no"));
}

/// The collector keeps the nodes and the data of an operation between its steps.
#[test]
fn a_collection_during_a_drag() {
    let mut h = page(ZONES);
    press(&mut h, 20.0, 10.0);
    h.moved(20.0, 30.0);
    eval(&mut h, "$('zone').id = ''; document.body.append(document.createElement('p'))");
    h.page.gc();
    h.up(20.0, 30.0);
    assert!(taken(&mut h).contains("data hello z"));
}

/// The strings of a drag are in the memory of the page outside of the heap: they have a limit.
#[test]
fn the_data_has_a_limit() {
    let mut h = page(ZONES);
    h.page.set_blob_limit(1000);
    eval(&mut h, "$('src').addEventListener('dragstart', (e) => e.dataTransfer.setData('text/plain', 'x'.repeat(2000)))");
    drag(&mut h, (20.0, 10.0), (20.0, 30.0));
    let log = taken(&mut h);
    assert!(log.contains("dragstart") && !log.contains("dragover"), "{log}");
    assert_eq!(eval(&mut h, "const d = new DataTransfer(), s = 'x'.repeat(1 << 24); d.setData('a/b', 'old'); d.setData('a/b', s); let n = 0; for (let i = 0; i < 1500; i++) if (d.items.add('', 't/' + i) !== null) n++; return [d.getData('a/b'), n]"), "old\n1023");
}
