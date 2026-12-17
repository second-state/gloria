//! `document.open`, `document.write`, and `document.close` of a document after its load, and of the document of a frame.
//!
//! The expected lines are those of Chrome 159 with a real server. `crates/gloria-ref/tests/chrome/document-open.html` has
//! the cases that need no server.

mod common;

use common::{empty, ORIGIN};
use gloria::host::ScriptedResponse;

/// The start of each page: `log` writes a line.
const START: &str = r##"<script>const log=(...a)=>console.log('#',...a); addEventListener('load',()=>log('window load')); document.addEventListener('DOMContentLoaded',()=>log('parsed'));</script>"##;

/// The files. A path with `slow` or `never` gets its answer after 300 ms.
const FILES: &[(&str, &str, &str)] = &[
    ("/s.js", "text/javascript", r##"console.log("#","s.js",document.readyState)"##),
    ("/w.js", "text/javascript", r##"console.log("#","w.js",document.readyState);document.write("<b>W</b>");console.log("#",document.body?document.body.innerHTML.length:0)"##),
    ("/slow.js", "text/javascript", r##"console.log("#","slow.js")"##),
    ("/slow.png", "image/gif", ""),
    ("/rel.png", "image/gif", ""),
    ("/never", "text/html", "other"),
    ("/a2", "text/html", "<p>a2"),
];

/// The path, the page after `START`, the lines of Chrome, and its requests.
const PAGES: &[(&str, &str, &str, &str)] = &[
    (
        "/a",
        r##"<p>old</p><script>addEventListener('load',()=>setTimeout(()=>{log(history.length);document.write('<title>n</title><b>new</b><script src=/s.js><\/script>');log(document.documentElement.outerHTML,document.readyState,location.pathname);document.close();log(document.readyState);setTimeout(()=>log(document.readyState,document.documentElement.outerHTML,history.length),300)},50))</script>"##,
        r##"parsed
window load
1
<html><head><title>n</title></head><body><b>new</b><script src="/s.js"></script></body></html> loading /a
loading
s.js loading
complete <html><head><title>n</title></head><body><b>new</b><script src="/s.js"></script></body></html> 1"##,
        "/a /s.js",
    ),
    (
        "/b",
        r##"<p>old</p><script>setTimeout(()=>{log('timer',document.readyState);document.write('<b>timer</b>');log(document.documentElement.outerHTML.length,document.readyState);setTimeout(()=>log(document.documentElement.outerHTML.slice(-120),document.readyState),900)},50)</script><p>mid</p><script src=/slow.js></script><p>rest</p>"##,
        r##"timer loading
51 loading
<html><head></head><body><b>timer</b></body></html> loading"##,
        "/b /slow.js",
    ),
    (
        "/c",
        r##"<p>old</p><script async src=/w.js></script><p>rest</p><script>setTimeout(()=>log(document.body.innerHTML.length,document.readyState),400)</script>"##,
        r##"parsed
w.js interactive
151
window load
151 complete"##,
        "/c /w.js",
    ),
    (
        "/d",
        r##"<iframe id=i></iframe><script>i.onload=()=>log('frame load');const d=i.contentDocument;d.open();d.write('<p>a</p>');setTimeout(()=>{log('later',document.readyState,d.readyState);d.close();log(document.readyState)},400)</script>"##,
        r##"parsed
later interactive loading
frame load
window load
complete"##,
        "/d",
    ),
    (
        "/e",
        r##"<iframe id=i></iframe><script>i.onload=()=>log('frame load');const d=i.contentDocument;d.open();d.write('<p>a</p><img src=/slow.png>');d.close();log(d.readyState);setTimeout(()=>{log('later',document.readyState,d.readyState)},900)</script>"##,
        r##"complete
parsed
frame load
window load
later complete complete"##,
        "/e /slow.png",
    ),
    (
        "/f",
        r##"<script defer src=/w.js></script><p>x</p><script>setTimeout(()=>log(document.body.innerHTML.length,document.readyState),400)</script>"##,
        r##"w.js interactive
100
parsed
window load
100 complete"##,
        "/f /w.js",
    ),
    (
        "/g",
        r##"<script>addEventListener('load',()=>setTimeout(()=>{location.href='/never';document.open();document.write('<b>stays</b>');document.close();setTimeout(()=>log(location.pathname,document.body.innerHTML),500)},20))</script>"##,
        r##"parsed
window load
/g <b>stays</b>"##,
        "/g /never",
    ),
    (
        "/h",
        r##"<script>addEventListener('load',()=>setTimeout(()=>{const s=document.createElement('script');s.src='/w.js';document.body.append(s);setTimeout(()=>log(document.body.innerHTML.length,document.body.innerHTML.includes('W')),300)},20))</script><p>keep"##,
        r##"parsed
window load
w.js complete
40
40 false"##,
        "/h /w.js",
    ),
    (
        "/i",
        r##"<script>addEventListener('load',()=>setTimeout(()=>{fetch('/slow.js').then(()=>log('fetch ok'),(e)=>log('fetch',e.name));const m=new Image();m.onload=()=>log('img');m.onerror=()=>log('img error');m.src='/slow.png';document.write('<b>x</b>');document.close();log('done')},20));</script>"##,
        r##"parsed
window load
done
fetch ok
img"##,
        "/i /slow.js /slow.png",
    ),
    (
        "/j",
        r##"<script>addEventListener('pagehide',()=>log('never'));addEventListener('beforeunload',()=>log('never2'));addEventListener('load',()=>setTimeout(()=>{document.write('<script>log(typeof log,document.referrer==="");onload=()=>{document.write("<i>again</i>");log(document.body.innerHTML,document.readyState)}<\/script>first');document.close();log('end',document.body.innerHTML,document.readyState)},20))</script>"##,
        r##"parsed
window load
function true
<i>again</i> loading
end <i>again</i> loading"##,
        "/j",
    ),
    (
        "/k",
        r##"<base href=/dir/><iframe id=i></iframe><script>const d=i.contentDocument;log(d.baseURI);d.write('<a href=x></a><img src=rel.png>');log(d.baseURI,d.querySelector('a').href);d.close();</script>"##,
        r##"ORIGIN/dir/
ORIGIN/k ORIGIN/x
parsed
window load"##,
        "/k /rel.png",
    ),
    (
        "/l",
        r##"<iframe id=i srcdoc='<p>frame</p>'></iframe><script>onload=()=>{const d=i.contentDocument;i.onload=()=>log('frame load',d.URL);d.write('<body onload="parent.log(1)">z');d.close();log('closed',d===i.contentDocument);i.contentWindow.location.reload();setTimeout(()=>log(i.contentDocument.body.innerHTML,i.contentDocument.URL),300)}</script>"##,
        r##"parsed
window load
frame load ORIGIN/l
closed true
frame load ORIGIN/l
<p>frame</p> about:srcdoc"##,
        "/l",
    ),
    (
        "/m",
        r##"<iframe id=i src=/a2></iframe><script>onload=()=>{const d=i.contentDocument;log(d.URL);d.write('z');d.close();log(d.URL,i.contentWindow.location.pathname,i.src);i.contentWindow.location.reload();setTimeout(()=>log(i.contentDocument.body.innerHTML,i.contentDocument.URL),300)}</script>"##,
        r##"parsed
window load
ORIGIN/a2
ORIGIN/m /m ORIGIN/a2
<p>a2</p> ORIGIN/a2"##,
        "/m /a2 /a2",
    ),
];

/// The accepted differences: the path, the lines of Chrome, and the lines here.
const DIFFERENT: &[(&str, &str, &str)] = &[
    // The document around the frame gets its own `load` after the task, not in the call of `close()`.
    ("/d", "window load\ncomplete", "interactive\nwindow load"),
    // An image that loads delays the end of the document (HTML Standard). Chrome does not know the image yet.
    ("/e", "complete\nparsed", "interactive\nparsed"),
    // A document that went away has no URL.
    ("/l", "closed true\nframe load ORIGIN/l", "closed true\nframe load "),
];

#[test]
fn the_pages_write_the_lines_of_chrome() {
    let mut wrong = Vec::new();
    for (path, page, lines, requests) in PAGES {
        let mut h = empty();
        let slow: Vec<String> = FILES.iter().filter(|(p, ..)| p.contains("slow") || p.contains("never")).map(|(p, ..)| format!("{ORIGIN}{p}")).collect();
        for (name, kind, text) in FILES {
            let body = if *kind == "image/gif" { GIF.to_vec() } else { text.as_bytes().to_vec() };
            h.net.respond("GET", &format!("{ORIGIN}{name}"), ScriptedResponse::new(200, kind, &body));
        }
        h.net.respond("GET", &format!("{ORIGIN}{path}"), ScriptedResponse::html(&format!("{START}{page}")));
        slow.iter().for_each(|url| h.net.hold("GET", url));
        h.page.navigate(&format!("{ORIGIN}{path}"));
        for i in 0..150 {
            h.page.pump();
            h.clock.advance(10.0);
            if i == 35 {
                slow.iter().for_each(|url| h.net.release("GET", url));
            }
        }
        let seen: Vec<String> = h.page.take_log().iter().filter_map(|l| l.text.strip_prefix("# ").map(str::to_string)).collect();
        let seen = seen.join("\n").replace(ORIGIN, "ORIGIN");
        let lines = DIFFERENT.iter().filter(|(p, ..)| p == path).fold(lines.to_string(), |text, (_, chrome, here)| {
            assert!(text.contains(chrome), "{path}");
            text.replacen(chrome, here, 1)
        });
        let asked: Vec<String> = h.net.take_requests().iter().map(|r| r.url.replace(ORIGIN, "")).collect();
        if seen != lines || asked.join(" ") != *requests {
            wrong.push(format!("{path}\n Chrome:\n{lines}\n {requests}\n Gloria:\n{seen}\n {}", asked.join(" ")));
        }
        h.page.check_incremental().unwrap_or_else(|e| panic!("{path}: {e}"));
    }
    assert!(wrong.is_empty(), "{} pages differ\n{}", wrong.len(), wrong.join("\n"));
}

const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x21\xf9\x04\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b";

#[test]
fn a_frame_with_srcdoc_shows_its_text_again() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html("<iframe id=i srcdoc='<p>one'></iframe>"));
    h.page.navigate(&format!("{ORIGIN}/"));
    (0..10).for_each(|_| drop(h.page.pump()));
    let mut seen = Vec::new();
    let steps = ["", "w().location.reload()", "i.setAttribute('srcdoc','<p>two')", "w().location.reload()", "w().location.href='about:blank'", "w().history.back()",
        "w().location.href='about:srcdoc'", "i.removeAttribute('srcdoc')"];
    for step in steps {
        h.page.eval(&format!("globalThis.w=()=>i.contentWindow;{step}")).unwrap();
        for _ in 0..10 {
            h.page.pump();
            h.clock.advance(20.0);
        }
        seen.push(h.page.eval("i.contentDocument.URL+' '+i.contentDocument.body.innerHTML").unwrap());
    }
    // The lines of Chrome 159.
    let one = "about:srcdoc <p>one</p>";
    let two = "about:srcdoc <p>two</p>";
    assert_eq!(seen, [one, one, two, two, "about:blank ", two, two, "about:blank "]);
}

#[test]
fn a_document_of_another_origin_does_not_get_the_text_of_srcdoc() {
    let mut h = empty();
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html("<iframe id=i src='https://other.test/'></iframe>"));
    h.net.respond("GET", "https://other.test/", ScriptedResponse::html("<script>onmessage=()=>{location.href='about:srcdoc'}</script>"));
    h.page.navigate(&format!("{ORIGIN}/"));
    (0..10).for_each(|_| drop(h.page.pump()));
    let mut run = |code: &str| {
        let result = h.page.eval(code).unwrap();
        for _ in 0..10 {
            h.page.pump();
            h.clock.advance(20.0);
        }
        result
    };
    run("i.contentDocument === null");
    // The attribute comes in the task in which the other document asks: the page loads the attribute, or it answers the
    // navigation. Each way the new document has the origin of the document around it.
    run("i.contentWindow.postMessage(1,'*');i.setAttribute('srcdoc','<p>secret')");
    assert_eq!(run("i.contentDocument.URL+i.contentDocument.body.innerHTML+i.contentWindow.origin"), format!("about:srcdoc<p>secret</p>{ORIGIN}"));
}
