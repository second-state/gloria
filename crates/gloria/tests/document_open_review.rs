//! Attack tests of `document.open`, `document.write`, and `document.close`: a script runs inside each step of the parser,
//! so it can remove, replace, or open the document again while the parser works.

mod common;

use common::{empty, Harness, ORIGIN};
use gloria::host::ScriptedResponse;

fn page(html: &str) -> Harness {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(html));
    h.net.respond("GET", &format!("{ORIGIN}/other"), ScriptedResponse::html("<p>other"));
    h.net.respond("GET", "https://other.test/", ScriptedResponse::html("<p>foreign<script>onmessage=()=>parent.postMessage(document.body.textContent,'*')</script>"));
    h.net.respond("GET", &format!("{ORIGIN}/w.js"), ScriptedResponse::new(200, "text/javascript", b"document.write('<u>w</u>')"));
    h.page.navigate(&format!("{ORIGIN}/"));
    turn(&mut h);
    h
}

fn turn(h: &mut Harness) {
    for _ in 0..20 {
        h.page.pump();
        h.clock.advance(20.0);
    }
    h.page.check_incremental().unwrap();
}

fn eval(h: &mut Harness, code: &str) -> String {
    let result = h.page.eval(code).unwrap_or_else(|e| format!("{e}"));
    turn(h);
    result
}

#[test]
fn text_that_the_parser_cannot_read_yet_has_a_limit() {
    for target in ["i.contentDocument", "document.implementation.createHTMLDocument('')", "document"] {
        let mut h = page("<iframe id=i></iframe>");
        h.page.set_message_limit(4 << 20);
        // A script with a file blocks the parser: the text after it waits.
        let code = format!("const d={target};d.open();d.write('<script src=/w.js><\\/script>');let t='x'.repeat(1<<20);for(let k=0;k<50;k++)d.write(t);'done'");
        assert_eq!(h.page.eval(&code).unwrap(), "done", "{target}");
        let held = h.page.message_memory();
        assert!(held <= 4 << 20, "{target}: {held}");
        turn(&mut h);
        let now = h.page.message_memory();
        assert!(now < 1 << 20, "{target}: {now}");
    }
}

#[test]
fn listeners_that_open_the_document_again_end() {
    let codes = [
        "const f=()=>{document.addEventListener('readystatechange',f);document.write('<p>a');document.close()};f()",
        "const f=()=>{addEventListener('load',f);document.open();document.write('<p>a');document.close()};f()",
        "const f=()=>{document.addEventListener('DOMContentLoaded',f);document.open();document.close()};f()",
        "window.f=()=>{document.open();document.write('<script>f()<\\/script>');document.close()};f()",
        "window.t='document.write(\"<script>eval(t)<\\\\/script>\")';eval(t)",
        "const d=i.contentDocument;i.onload=()=>{d.open();d.write('<p>');d.close()};d.open();d.close()",
        "class E extends HTMLElement{connectedCallback(){document.open();document.write('<x-e></x-e>');document.close()}};customElements.define('x-e',E);document.write('<x-e></x-e>')",
        "window.n=0;new MutationObserver(()=>{if(n++<300)document.open();document.write('<p>');document.close()}).observe(document,{childList:true,subtree:true});document.write('<p>')",
    ];
    for code in codes {
        let mut h = page("<iframe id=i></iframe><p>start");
        eval(&mut h, code);
        // The page works after it.
        h.page.navigate(&format!("{ORIGIN}/other"));
        turn(&mut h);
        assert_eq!(eval(&mut h, "document.body.textContent"), "other", "{code}");
    }
}

#[test]
fn a_frame_that_goes_away_while_its_parser_works() {
    let codes = [
        "d.write('<p>a<script>frameElement.remove()<\\/script><p>b');d.write('c');d.close()",
        "d.write('<p>a<script>parent.i.src=\"/other\"<\\/script><p>b');d.write('c')",
        "d.write('<p>a<script>location.href=\"/other\"<\\/script><p>b');d.write('c');d.close()",
        "d.addEventListener('readystatechange',()=>i.remove());d.write('x');d.close()",
        "d.open();d.addEventListener('readystatechange',()=>i.remove());d.write('x');d.close()",
        "d.open();i.contentWindow.onload=()=>i.remove();d.write('x');d.close()",
        "i.onload=()=>i.remove();d.open();d.write('x');d.close()",
        "d.open();d.write('<script src=/w.js><\\/script>tail');i.remove()",
        "d.open();d.write('<script src=/w.js><\\/script>tail');d.open();d.write('new');d.close()",
        "d.open();d.write('<script defer src=/w.js><\\/script>tail');d.close();d.write('new')",
        "d.write('<p>a');document.body.innerHTML='';d.write('b');d.close();d.open()",
        "d.write('<p>a');document.write('top');d.write('b');d.close();document.close()",
        "d.write('<script>parent.document.open();parent.document.write(1)<\\/script>');d.write('b');d.close()",
        "d.write('<iframe id=j></iframe>');const e=d.getElementById('j').contentDocument;e.write('<script>parent.frameElement.remove()<\\/script>');e.write('z');e.close();d.write('y')",
    ];
    for code in codes {
        let mut h = page("<iframe id=i></iframe><p>start");
        eval(&mut h, &format!("const i=document.getElementById('i'),d=i.contentDocument;{code}"));
        eval(&mut h, "'a'");
        h.page.navigate(&format!("{ORIGIN}/other"));
        turn(&mut h);
        assert_eq!(eval(&mut h, "document.body.textContent"), "other", "{code}");
    }
}

#[test]
fn a_document_that_went_away_changes_nothing() {
    let mut h = page("<iframe id=i></iframe><script>onmessage=(e)=>{window.said=e.data}</script>");
    eval(&mut h, "window.d=i.contentDocument;window.w=i.contentWindow;i.src='https://other.test/'");
    for call in ["d.open()", "d.write('<p>mine')", "d.close()"] {
        eval(&mut h, call);
        assert_eq!(eval(&mut h, "String(i.contentDocument)"), "null", "{call}");
    }
    eval(&mut h, "i.contentWindow.postMessage(1,'*')");
    let text = eval(&mut h, "said");
    assert!(text.starts_with("foreign"), "{text}");
    // The members of one document do not run for another object.
    assert!(eval(&mut h, "Document.prototype.write.call({},'x')").contains("TypeError"));
    assert!(eval(&mut h, "Document.prototype.open.call(i.contentWindow)").contains("TypeError"));
}

#[test]
fn a_written_frame_keeps_its_sandbox_and_its_policy() {
    let mut h = page("<iframe id=i sandbox=allow-same-origin></iframe><iframe id=j></iframe>");
    // The sandbox permits no script, also in the text of the document around the frame.
    eval(&mut h, "i.contentDocument.write('<script>parent.ran=1<\\/script><img src=x onerror=parent.ran=2>');i.contentDocument.close()");
    assert_eq!(eval(&mut h, "String(window.ran)"), "undefined");
    let mut h = page("<meta http-equiv=Content-Security-Policy content=\"script-src 'nonce-a'\"><script nonce=a>const i=document.createElement('iframe');document.body?.append(i)||document.documentElement.append(i);i.contentDocument.write('<script>parent.ran=1<\\/script>');i.contentDocument.close();document.write('<script>window.ran=3<\\/script>')</script>");
    assert_eq!(eval(&mut h, "String(window.ran)"), "undefined");
}

#[test]
fn the_page_that_it_leaves_cannot_open_its_document() {
    let mut h = page("<script>for(const t of ['pagehide','unload','beforeunload'])addEventListener(t,()=>{document.open();document.write('<p>stay');document.close()});document.addEventListener('visibilitychange',()=>document.write('stay'))</script><p>start");
    h.page.navigate(&format!("{ORIGIN}/other"));
    turn(&mut h);
    assert_eq!(eval(&mut h, "document.body.textContent+document.querySelectorAll('p').length"), "other1");
}

#[test]
fn a_document_without_a_window_keeps_its_parser_nodes() {
    let mut h = page("<p>start");
    let code = "const d=document.implementation.createHTMLDocument('');d.open();d.write('<table><tr><td>');
        const junk=()=>{let a=[];for(let k=0;k<20000;k++)a.push({k});return a.length};junk();
        d.body.textContent='';junk();d.write('x<b>y');junk();d.documentElement.remove();junk();d.write('z</b></table>tail');d.close();
        d.write('<!--c-->');d.write('<p>new');d.close();d.documentElement.outerHTML";
    assert_eq!(eval(&mut h, code), "<html><head></head><body><p>new</p></body></html>");
}
