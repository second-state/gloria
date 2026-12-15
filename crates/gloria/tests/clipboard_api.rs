//! The clipboard for scripts: `navigator.clipboard` and `ClipboardItem` (Clipboard API; docs/browser-design.md,
//! section 7, "The clipboard for scripts").

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{empty, Harness, PLAIN};
use gloria::host::{Clipboard, ScriptedResponse};

const SITE: &str = "https://site.test";

#[derive(Default)]
struct State {
    text: String,
    html: String,
    /// The URLs of the documents that asked for the content, and the answer of the host.
    asked: Vec<String>,
    refuse: bool,
}

#[derive(Clone, Default)]
struct Board(Rc<RefCell<State>>);

impl Clipboard for Board {
    fn read_text(&mut self) -> Option<String> {
        Some(self.0.borrow().text.clone()).filter(|t| !t.is_empty())
    }
    fn write_text(&mut self, text: &str) {
        let mut state = self.0.borrow_mut();
        state.text = text.to_string();
        state.html.clear();
    }
    fn read_html(&mut self) -> Option<String> {
        Some(self.0.borrow().html.clone()).filter(|t| !t.is_empty())
    }
    fn write_html(&mut self, html: &str) {
        self.0.borrow_mut().html = html.to_string();
    }
    fn allow_script_read(&mut self, url: &str) -> bool {
        let mut state = self.0.borrow_mut();
        state.asked.push(url.to_string());
        !state.refuse
    }
}

/// `go(f)`: runs an asynchronous function and puts its result or the name of its error into `out`.
const GO: &str = "<script>var out = []; var go = (f) => { (async () => f())().then((v) => out.push(String(v)), (e) => out.push(e.name)); };</script>";

fn open(site: &str, html: &str, files: &[(&str, &str)]) -> (Harness, Board) {
    let mut h = empty();
    let board = Board::default();
    h.page.set_clipboard(Box::new(board.clone()));
    h.net.respond("GET", &format!("{site}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{GO}{html}")));
    for (url, html) in files {
        h.net.respond("GET", url, ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{GO}{html}")));
    }
    h.page.navigate(&format!("{site}/"));
    for _ in 0..6 {
        h.settle();
    }
    h.clock.advance(1000.0);
    (h, board)
}

fn js(h: &mut Harness, code: &str) -> String {
    let r = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    r
}

fn run(h: &mut Harness, code: &str) -> String {
    js(h, &format!("go(async () => {{ {code} }}); 0"));
    h.settle();
    js(h, "out.splice(0).join()")
}

fn frame(h: &mut Harness, index: usize, code: &str) -> String {
    h.page.eval_in_frame(index, &format!("go(async () => {{ {code} }}); 0")).unwrap();
    h.settle();
    h.page.eval_in_frame(index, "out.splice(0).join()").unwrap()
}

#[test]
fn a_script_writes_and_reads_the_clipboard_after_an_action_of_the_user() {
    let (mut h, board) = open(SITE, "<div style='height:50px'></div>", &[]);
    assert_eq!(run(&mut h, "return navigator.clipboard.writeText('early')"), "NotAllowedError");
    assert_eq!(run(&mut h, "return navigator.clipboard.readText()"), "NotAllowedError");
    h.click(10.0, 10.0);
    assert_eq!(run(&mut h, "return navigator.clipboard.writeText('caf\\u00e9')"), "undefined");
    assert_eq!(board.0.borrow().text, "caf\u{e9}");
    assert_eq!(run(&mut h, "return navigator.clipboard.readText()"), "caf\u{e9}");
    assert_eq!(run(&mut h, "const old = navigator.clipboard.readText(); navigator.clipboard.writeText('new'); return (await old) + ' ' + await navigator.clipboard.readText()"), "caf\u{e9} new");
    // The activation of the user ends after five seconds.
    h.clock.advance(6000.0);
    assert_eq!(run(&mut h, "return navigator.clipboard.writeText('late')"), "NotAllowedError");
    assert_eq!(run(&mut h, "return navigator.clipboard.read()"), "NotAllowedError");
    assert_eq!(board.0.borrow().text, "new");
    // A click of a script is not an action of the user.
    assert_eq!(run(&mut h, "document.body.click(); return navigator.clipboard.readText()"), "NotAllowedError");
}

#[test]
fn items_have_text_and_html() {
    let (mut h, board) = open(SITE, "<div style='height:50px'></div>", &[]);
    h.click(10.0, 10.0);
    let write = "await navigator.clipboard.write([new ClipboardItem({ 'text/plain': 'plain', 'text/html': Promise.resolve(new Blob(['<b>rich</b>'], { type: 'text/html' })) })]); return 1";
    assert_eq!(run(&mut h, write), "1");
    assert_eq!((board.0.borrow().text.clone(), board.0.borrow().html.clone()), ("plain".to_string(), "<b>rich</b>".to_string()));
    let read = "const l = await navigator.clipboard.read(); const i = l[0]; const b = await i.getType('text/html'); return [l.length, i instanceof ClipboardItem, i.types.join('+'), b instanceof Blob, b.type, await b.text(), await (await i.getType('text/plain')).text(), i.presentationStyle].join(' ')";
    assert_eq!(run(&mut h, read), "1 true text/plain+text/html true text/html <b>rich</b> plain unspecified");
    assert_eq!(run(&mut h, "const l = await navigator.clipboard.read(); return l[0].getType('image/png')"), "NotFoundError");
    // HTML alone replaces the text too.
    assert_eq!(run(&mut h, "await navigator.clipboard.write([new ClipboardItem({ 'text/html': '<i>x</i>' })]); return (await navigator.clipboard.read())[0].types.join() + '|' + await navigator.clipboard.readText()"), "text/html|");
    // An empty clipboard has no item.
    *board.0.borrow_mut() = State::default();
    assert_eq!(run(&mut h, "return (await navigator.clipboard.read()).length"), "0");
    // What does not work changes nothing.
    board.0.borrow_mut().text = "kept".to_string();
    for (code, error) in [
        ("await navigator.clipboard.write([new ClipboardItem({ 'image/png': new Blob(['x']) })])", "NotAllowedError"),
        ("const i = new ClipboardItem({ 'text/plain': 'x' }); await navigator.clipboard.write([i, i])", "NotAllowedError"),
        ("await navigator.clipboard.write([{ types: ['text/plain'] }])", "TypeError"),
        ("await navigator.clipboard.write([new ClipboardItem({ 'text/plain': Promise.reject(new RangeError('x')) })])", "RangeError"),
        ("await navigator.clipboard.writeText('x'.repeat(17 * 1024 * 1024))", "NotAllowedError"),
        ("new ClipboardItem({})", "TypeError"),
        ("new ClipboardItem({ 'no type': 'x' })", "TypeError"),
        ("await navigator.clipboard.readText.call({})", "TypeError"),
        ("new Clipboard()", "TypeError"),
    ] {
        assert_eq!(run(&mut h, code), error, "{code}");
    }
    assert_eq!(run(&mut h, "await navigator.clipboard.write([]); return navigator.clipboard.readText()"), "kept");
    assert_eq!(js(&mut h, "['text/plain', 'text/html', 'image/png', 'TEXT/PLAIN'].map((t) => ClipboardItem.supports(t)).join()"), "true,true,false,false");
    assert_eq!(js(&mut h, "[navigator.clipboard === navigator.clipboard, navigator.clipboard instanceof EventTarget, String(navigator.clipboard), String(new ClipboardItem({ 'text/plain': 'x' }))].join()"), "true,true,[object Clipboard],[object ClipboardItem]");
}

#[test]
fn the_host_decides_if_a_script_reads() {
    let (mut h, board) = open(SITE, "<div style='height:50px'></div>", &[]);
    board.0.borrow_mut().text = "secret".to_string();
    assert_eq!(run(&mut h, "return navigator.clipboard.readText()"), "NotAllowedError");
    assert!(board.0.borrow().asked.is_empty(), "the page asks the host only after an action of the user");
    board.0.borrow_mut().refuse = true;
    h.click(10.0, 10.0);
    assert_eq!(run(&mut h, "return navigator.clipboard.readText()"), "NotAllowedError");
    assert_eq!(run(&mut h, "return navigator.clipboard.read()"), "NotAllowedError");
    assert_eq!(board.0.borrow().asked, [format!("{SITE}/"), format!("{SITE}/")]);
    assert_eq!(run(&mut h, "return navigator.clipboard.writeText('mine')"), "undefined", "a write does not ask");
    board.0.borrow_mut().refuse = false;
    assert_eq!(run(&mut h, "return navigator.clipboard.readText()"), "mine");
}

#[test]
fn a_page_without_a_clipboard_of_the_host_keeps_the_text() {
    let mut h = empty();
    h.net.respond("GET", &format!("{SITE}/"), ScriptedResponse::html(&format!("<!doctype html>{PLAIN}{GO}<input id=i>")));
    h.page.navigate(&format!("{SITE}/"));
    for _ in 0..4 {
        h.settle();
    }
    h.clock.advance(1000.0);
    h.click_id("i");
    assert_eq!(run(&mut h, "await navigator.clipboard.writeText('own'); return navigator.clipboard.readText()"), "own");
    // The paste of the user has the same clipboard.
    assert!(h.page.paste());
    assert_eq!(h.value("i"), "own");
}

#[test]
fn only_a_secure_context_has_the_clipboard() {
    let names = "[typeof navigator.clipboard, 'clipboard' in navigator, typeof Clipboard, typeof ClipboardItem, isSecureContext].join()";
    let (mut h, _) = open("http://site.test", &format!("<iframe src={SITE}/f></iframe>"), &[(&format!("{SITE}/f"), "")]);
    assert_eq!(js(&mut h, names), "undefined,false,undefined,undefined,false");
    // A secure document in a document that is not secure is not a secure context.
    assert_eq!(h.page.eval_in_frame(0, names).unwrap(), "undefined,false,undefined,undefined,false");
    let (mut h, _) = open(SITE, "<iframe srcdoc='x'></iframe>", &[]);
    assert_eq!(js(&mut h, names), "object,true,function,function,true");
    assert_eq!(h.page.eval_in_frame(0, names).unwrap(), "object,true,function,function,true", "the document has the origin of its parent");
}

#[test]
fn attack_a_frame_of_another_origin_gets_no_clipboard() {
    let page = "<iframe src=https://other.test/f style='width:200px;height:100px;border:0;display:block'></iframe><iframe src=/own style='width:200px;height:100px;border:0;display:block'></iframe><iframe sandbox=allow-scripts src=/box style='width:200px;height:100px;border:0;display:block'></iframe>";
    let (mut h, board) = open(SITE, page, &[("https://other.test/f", "<p>other"), (&format!("{SITE}/own"), "<p>own"), (&format!("{SITE}/box"), "<p>box")]);
    board.0.borrow_mut().text = "secret".to_string();
    // The user clicks in each frame. The index is the order of the records of the page.
    for (index, y, allowed) in [(0, 10.0, false), (1, 110.0, true), (2, 210.0, false)] {
        h.clock.advance(1000.0);
        h.click(10.0, y);
        let read = frame(&mut h, index, "return navigator.clipboard.readText()");
        let items = frame(&mut h, index, "return (await navigator.clipboard.read()).length");
        assert_eq!((read.as_str(), items.as_str()), if allowed { ("secret", "1") } else { ("NotAllowedError", "NotAllowedError") }, "frame {index}");
        let write = frame(&mut h, index, "await navigator.clipboard.writeText('mine'); return 1");
        let item = frame(&mut h, index, "await navigator.clipboard.write([new ClipboardItem({ 'text/plain': 'mine' })]); return 1");
        assert_eq!((write.as_str(), item.as_str()), if allowed { ("1", "1") } else { ("NotAllowedError", "NotAllowedError") }, "frame {index}");
        assert_eq!(board.0.borrow().text, if allowed { "mine" } else { "secret" });
        board.0.borrow_mut().text = "secret".to_string();
    }
    assert!(board.0.borrow().asked.iter().all(|u| u.starts_with(&format!("{SITE}/own"))), "{:?}", board.0.borrow().asked);
}

#[test]
fn attack_a_document_that_the_page_unloaded_writes_nothing() {
    let (mut h, board) = open(SITE, "<iframe id=f src=/own></iframe>", &[(&format!("{SITE}/own"), "own")]);
    h.click(10.0, 10.0);
    js(&mut h, "window.old = frames[0].navigator.clipboard; window.item = new ClipboardItem({ 'text/plain': new Promise((r) => { window.finish = r; }) }); window.waits = old.write([item]).then(() => out.push('wrote'), (e) => out.push(e.name)); 0");
    js(&mut h, "document.getElementById('f').remove(); finish('late'); 0");
    h.settle();
    js(&mut h, "go(() => old.writeText('later')); go(() => old.readText()); 0");
    h.settle();
    assert_eq!(board.0.borrow().text, "");
    assert!(!js(&mut h, "out.join()").contains("wrote"));
}

#[test]
fn attack_one_action_gives_a_limited_number_of_late_writes() {
    // The value of an item can come after the activation ended. Each call of `write` in the activation gives one write.
    let (mut h, board) = open(SITE, "<div style='height:50px'></div>", &[]);
    h.click(10.0, 10.0);
    js(&mut h, "window.ends = []; for (let i = 0; i < 20; i++) go(async () => { await navigator.clipboard.write([new ClipboardItem({ 'text/plain': new Promise((r) => ends.push(r)) })]); return 'w'; }); 0");
    h.clock.advance(10_000.0);
    js(&mut h, "ends.forEach((r, i) => r('v' + i)); 0");
    h.settle();
    let out = js(&mut h, "out.splice(0).join()");
    assert_eq!(out.split(',').filter(|r| *r == "w").count(), 8, "{out}");
    assert_eq!(out.matches("NotAllowedError").count(), 12, "{out}");
    assert!(board.0.borrow().text.starts_with('v'));
    assert_eq!(run(&mut h, "return navigator.clipboard.writeText('x')"), "NotAllowedError");
}

/// A host that does not know the function must not give the clipboard of the system to a script.
#[test]
fn a_host_refuses_the_read_of_a_script_by_default() {
    struct Plain;
    impl Clipboard for Plain {
        fn read_text(&mut self) -> Option<String> {
            Some("secret".to_string())
        }
        fn write_text(&mut self, _: &str) {}
    }
    assert!(!Plain.allow_script_read("https://a.test/"));
}
