//! Small differences from Chrome that a review found: the alpha of a color, the data of the input events, the handlers
//! of the clipboard events, and a link in an editing host. The expected values are the values of Chrome 159.

mod common;

use common::{harness, Harness, ORIGIN, PLAIN};

struct Board(&'static str);

impl gloria::host::Clipboard for Board {
    fn read_text(&mut self) -> Option<String> {
        Some(self.0.to_string())
    }
    fn write_text(&mut self, _: &str) {}
}

fn page(body: &str) -> Harness {
    harness(&format!("<!doctype html>{PLAIN}<script>const $ = (s) => document.getElementById(s); let log = []; const take = () => {{ const l = log; log = []; return l.join(' '); }};</script><body>{body}"))
}

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("String((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn the_alpha_of_a_color() {
    let mut h = page("<p id=p>p</p>");
    for (color, text) in [
        ("rgba(0,0,0,.1)", "rgba(0, 0, 0, 0.1)"),
        ("#00000019", "rgba(0, 0, 0, 0.098)"),
        ("rgba(0,0,0,.102)", "rgba(0, 0, 0, 0.1)"),
        ("rgba(1,2,3,.005)", "rgba(1, 2, 3, 0.004)"),
        ("rgba(0,0,0,.55)", "rgba(0, 0, 0, 0.55)"),
        ("rgba(0,0,0,.555)", "rgba(0, 0, 0, 0.557)"),
        ("hsla(120,50%,50%,.333)", "rgba(64, 191, 64, 0.333)"),
        ("#00000080", "rgba(0, 0, 0, 0.5)"),
        ("rgba(0,0,0,.997)", "rgba(0, 0, 0, 0.996)"),
        ("rgba(0,0,0,.001)", "rgba(0, 0, 0, 0)"),
        ("rgba(0,0,0,.999)", "rgb(0, 0, 0)"),
    ] {
        assert_eq!(eval(&mut h, &format!("$('p').style.color = '{color}'; return getComputedStyle($('p')).color")), text, "{color}");
    }
}

#[test]
fn the_data_of_the_input_events() {
    let mut h = page("<input id=i maxlength=8><textarea id=t></textarea>
        <script>for (const k of ['beforeinput', 'input']) document.addEventListener(k, (e) => log.push(k[0] + ':' + e.inputType + ':' + JSON.stringify(e.data)));</script>");
    h.click_id("i");
    h.text("abc");
    assert_eq!(eval(&mut h, "return take()"), "b:insertText:\"abc\" i:insertText:\"abc\"");
    h.page.set_clipboard(Box::new(Board("de")));
    h.page.paste();
    assert!(eval(&mut h, "return take()").ends_with("i:insertFromPaste:\"de\""));
    // `maxlength` cuts the text.
    h.text("fghij");
    assert_eq!(eval(&mut h, "return take()"), "b:insertText:\"fghij\" i:insertText:\"fgh\"");
    h.text("k");
    assert_eq!(eval(&mut h, "return take() + $('i').value"), "b:insertText:\"k\"abcdefgh");
    h.key("Backspace");
    assert!(eval(&mut h, "return take()").ends_with("i:deleteContentBackward:null"));
    h.click_id("t");
    h.text("\u{e9}\u{4e2d}");
    assert_eq!(eval(&mut h, "return take()"), "b:insertText:\"\u{e9}\u{4e2d}\" i:insertText:\"\u{e9}\u{4e2d}\"");
    h.key("Enter");
    assert!(eval(&mut h, "return take()").ends_with("i:insertLineBreak:null"));
}

#[test]
fn the_handlers_of_the_clipboard() {
    let mut h = page("<input id=i value=abc oncopy=\"log.push('attr')\" onpaste=\"log.push(event.type); return false\"><p id=p contenteditable>p</p>");
    assert_eq!(
        eval(&mut h, "return ['oncopy', 'oncut', 'onpaste'].map((k) => [k in $('p'), k in document, k in window, k in SVGElement.prototype, $('p')[k], typeof $('i')[k]].join()).join(' ')"),
        "true,true,false,true,,function true,true,false,true,,object true,true,false,true,,function"
    );
    eval(&mut h, "document.oncopy = (e) => log.push(e.constructor.name); $('i').oncut = (e) => e.preventDefault()");
    h.click_id("i");
    eval(&mut h, "$('i').select()");
    h.page.copy();
    h.page.set_clipboard(Box::new(Board("x")));
    h.page.paste();
    h.page.cut();
    assert_eq!(eval(&mut h, "return take() + ' ' + $('i').value"), "attr ClipboardEvent paste abc");
}

#[test]
fn a_link_in_an_editing_host() {
    let mut h = page("<div contenteditable id=h>text <a id=a href=/a>link</a> <span contenteditable=false><a id=b href=/b>link</a></span></div>");
    h.click_id("a");
    eval(&mut h, "$('a').click()");
    h.settle();
    assert_eq!(h.net.requests().len(), 0);
    assert_eq!(eval(&mut h, "return document.activeElement.id"), "h");
    h.text("X");
    assert!(eval(&mut h, "return $('a').textContent").contains('X'));
    // A part that the user cannot edit is a usual link.
    h.click_id("b");
    h.settle();
    assert_eq!(h.net.requests()[0].url, format!("{ORIGIN}/b"));
}
