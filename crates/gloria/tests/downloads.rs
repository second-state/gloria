//! The files that the page gives to the host (`PageEvent::Download`): the `download` attribute, the header
//! `Content-Disposition`, and the responses that the page cannot show.

mod common;

use common::{empty, harness, Harness};
use gloria::download::Download;
use gloria::host::{Request, ScriptedResponse};
use gloria::navigate::PageEvent;

const ORIGIN: &str = "http://portal.test";

fn js(h: &mut Harness, code: &str) -> String {
    let out = h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"));
    h.settle();
    out
}

fn header<'a>(r: &'a Request, name: &str) -> Option<&'a str> {
    r.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// The downloads, and the reasons of the refused ones.
fn downloads(h: &mut Harness) -> (Vec<Download>, Vec<String>) {
    h.settle();
    let (mut files, mut blocked) = (Vec::new(), Vec::new());
    for e in h.page.take_events() {
        match e {
            PageEvent::Download(d) => files.push(*d),
            PageEvent::DownloadBlocked { reason, .. } => blocked.push(reason),
            _ => {}
        }
    }
    (files, blocked)
}

fn attachment(kind: &str, value: &str, body: &[u8]) -> ScriptedResponse {
    ScriptedResponse::new(200, kind, body).header("Content-Disposition", value)
}

#[test]
fn a_link_with_the_attribute_gives_a_file() {
    let mut h = harness(
        "<a id=a href='/files/report?id=1' download='../My report.pdf' referrerpolicy=no-referrer>a</a> <a id=b href='/files/%E4%BD%A0.zip' download>b</a>\
         <a id=c href='data:text/csv;charset=utf-8,a%2Cb' download=table>c</a> <a id=d href='/next' download='x'>d</a>",
    );
    h.page.take_events();
    h.click_id("a");
    let (files, _) = downloads(&mut h);
    let d = &files[0];
    assert_eq!((d.url.as_str(), d.file_name.as_str(), d.mime_type.as_str()), ("http://portal.test/files/report?id=1", "_._My report.pdf", ""));
    assert_eq!((d.origin.as_str(), d.user_action, d.length, &d.data), (ORIGIN, true, None, &None));
    let r = d.request.as_ref().unwrap();
    assert_eq!((r.url.as_str(), r.method.as_str(), header(r, "Referer")), ("http://portal.test/files/report?id=1", "GET", None));
    h.click_id("b");
    h.click_id("c");
    let (files, _) = downloads(&mut h);
    assert_eq!(files[0].file_name, "\u{4f60}.zip");
    assert_eq!((files[1].file_name.as_str(), files[1].mime_type.as_str(), files[1].data.as_ref().unwrap().bytes()), ("table.csv", "text/csv", &b"a,b"[..]));
    assert!(files[1].request.is_none());
    // The page sent no request, and it did not navigate.
    assert!(h.net.requests().is_empty());
    assert_eq!(h.page.url(), "http://portal.test/");
    // `preventDefault` stops the download.
    js(&mut h, "d.addEventListener('click', e => e.preventDefault())");
    h.click_id("d");
    assert_eq!(downloads(&mut h), (vec![], vec![]));
}

#[test]
fn a_script_gives_the_file_of_a_blob() {
    let mut h = harness("");
    // The usual code of a page: the element is not in the tree, and the URL goes away at once.
    js(&mut h, "const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob(['hello'], {type: 'text/plain;charset=utf-8'})); a.download = 'note'; a.click(); URL.revokeObjectURL(a.href); a.href = 'x:'");
    let (files, _) = downloads(&mut h);
    let d = &files[0];
    assert!(d.url.starts_with("blob:http://portal.test/"));
    assert_eq!((d.file_name.as_str(), d.mime_type.as_str(), d.length, d.user_action), ("note.txt", "text/plain", Some(5), false));
    assert_eq!(d.data.as_ref().unwrap().bytes(), b"hello");
    // A URL that no document has.
    h.page.set_download_limit(9);
    h.click(1.0, 1.0);
    js(&mut h, "a.href = 'blob:http://portal.test/1'; a.click()");
    assert_eq!(downloads(&mut h), (vec![], vec![]));
}

#[test]
fn a_link_to_another_origin_navigates() {
    let mut h = harness("<a id=a href='http://other.test/x' download='evil.exe'>a</a>");
    h.net.respond("GET", "http://other.test/x", ScriptedResponse::html("<title>Other</title>"));
    h.click_id("a");
    assert_eq!(downloads(&mut h), (vec![], vec![]));
    assert_eq!(h.page.title(), "Other");
    // The server of the other origin asks for a download: its name counts, not the name of the link.
    let mut h = harness("<a id=a href='http://other.test/x' download='evil.exe'>a</a>");
    h.net.respond("GET", "http://other.test/x", attachment("text/plain", "attachment; filename=good.txt", b"x"));
    h.click_id("a");
    let (files, _) = downloads(&mut h);
    assert_eq!((files[0].file_name.as_str(), files[0].origin.as_str()), ("good.txt", ORIGIN));
    assert_eq!(h.page.url(), "http://portal.test/");
}

#[test]
fn an_attachment_is_a_download_and_the_document_stays() {
    let mut h = harness("<title>Start</title><a id=a href='/get'>a</a>");
    h.net.respond(
        "GET",
        "http://portal.test/get",
        attachment("text/html", "attachment; filename=\"a.html\"; filename*=UTF-8''%E4%BD%A0.html", b"<title>bad</title>").header("Content-Length", "18").header("Set-Cookie", "s=1"),
    );
    h.page.take_events();
    h.click_id("a");
    let events: Vec<PageEvent> = h.page.take_events().into_iter().filter(|e| !matches!(e, PageEvent::TextInputChanged)).collect();
    let url = "http://portal.test/get".to_string();
    let [PageEvent::NavigationStarted { url: a }, PageEvent::Download(d), PageEvent::NavigationAborted { url: b }] = &events[..] else { panic!("{events:?}") };
    assert_eq!((a, b), (&url, &url));
    assert_eq!((d.file_name.as_str(), d.mime_type.as_str(), d.length, d.user_action), ("\u{4f60}.html", "text/html", Some(18), true));
    // The host sends this request, with the cookies of now.
    let r = d.request.as_ref().unwrap();
    assert_eq!((r.url.as_str(), header(r, "Cookie"), header(r, "Referer")), (url.as_str(), Some("s=1"), Some("http://portal.test/")));
    assert!(d.data.is_none());
    assert_eq!((h.page.url(), h.page.title(), h.page.history().0.len()), ("http://portal.test/", "Start", 1));
    assert!(!h.page.is_loading());
}

#[test]
fn inline_and_errors_show_the_document() {
    let mut h = empty();
    for (status, value) in [(200, "inline; filename=a.html"), (404, "attachment; filename=a.html")] {
        let mut r = ScriptedResponse::html("<title>Shown</title>").header("Content-Disposition", value);
        r.status = status;
        h.net.respond("GET", "http://portal.test/x", r);
        h.page.navigate("http://portal.test/x");
        assert_eq!(downloads(&mut h), (vec![], vec![]));
        assert_eq!(h.page.title(), "Shown", "{value}");
        h.page.load_html("", "http://portal.test/");
    }
}

#[test]
fn a_type_that_the_page_cannot_show_is_a_download() {
    let mut h = empty();
    h.net.respond("GET", "http://portal.test/a/file.zip?x", ScriptedResponse::new(200, "application/zip", b"PK"));
    h.page.navigate("http://portal.test/a/file.zip?x");
    h.settle();
    let events = h.page.take_events();
    assert!(matches!(&events[1..], [PageEvent::UnsupportedContent { .. }, PageEvent::Download(d), PageEvent::NavigationAborted { .. }] if d.file_name == "file.zip" && d.user_action == false), "{events:?}");
}

/// A second request of a form can repeat an action of the server, so the event has the bytes.
#[test]
fn the_response_of_a_form_has_its_bytes() {
    let mut h = harness("<form method=post action=/export><input name=a value=1><button id=b>b</button></form>");
    h.net.respond("POST", "http://portal.test/export", attachment("text/csv", "attachment", b"1,2"));
    h.click_id("b");
    let (files, _) = downloads(&mut h);
    let d = &files[0];
    assert_eq!((d.file_name.as_str(), d.data.as_ref().unwrap().bytes()), ("export.csv", &b"1,2"[..]));
    let r = d.request.as_ref().unwrap();
    assert_eq!((r.method.as_str(), &r.body[..]), ("POST", &b"a=1"[..]));
    // A large response: the host decides about a second request.
    h.net.respond("POST", "http://portal.test/export", attachment("text/csv", "attachment", &vec![b'x'; (64 << 20) + 1]));
    h.click_id("b");
    let (files, _) = downloads(&mut h);
    assert!(files[0].data.is_none() && files[0].request.is_some());
    assert!(!h.page.is_loading());
}

#[test]
fn the_host_can_read_the_name_from_the_response() {
    let mut h = harness("<a id=a href='/r' download>a</a>");
    h.click_id("a");
    let (files, _) = downloads(&mut h);
    let name = |headers: &[(&str, &str)]| files[0].name_of_response(&headers.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>());
    assert_eq!(name(&[]), "r");
    assert_eq!(name(&[("content-type", "application/pdf; x=y")]), "r.pdf");
    assert_eq!(name(&[("Content-Disposition", "attachment; filename=\"../a.txt\"")]), "_._a.txt");
}

#[test]
fn a_frame_can_ask_for_a_download() {
    let mut h = empty();
    h.net.respond("GET", "http://other.test/f", attachment("application/zip", "attachment; filename=f.zip", b"PK"));
    h.page.load_html("<title>T</title><iframe src='http://other.test/f'></iframe>", "http://portal.test/");
    h.settle();
    let events = h.page.take_events();
    assert!(events.iter().any(|e| matches!(e, PageEvent::Download(d) if d.file_name == "f.zip" && d.origin == ORIGIN)), "{events:?}");
    // The events of the navigation of a frame stay in the page.
    assert!(!events.iter().any(|e| matches!(e, PageEvent::NavigationAborted { .. } | PageEvent::UnsupportedContent { .. })), "{events:?}");
}

// ---- The attack tests ----

#[test]
fn a_sandbox_without_the_token_gives_no_file() {
    let cases = [("sandbox='allow-scripts allow-same-origin'", 0), ("sandbox='allow-scripts allow-same-origin allow-downloads'", 1), ("", 1)];
    for (sandbox, count) in cases {
        for content in [
            "<a id=a download href='/x'>a</a><script>a.click()</script>",
            "<a id=a download href='data:,x'>a</a><script>a.click()</script>",
            "<script>const a = document.createElement('a'); a.download = ''; a.href = URL.createObjectURL(new Blob(['x'])); a.click()</script>",
            "<script>location.href = '/get'</script>",
            "<meta http-equiv=refresh content='0; url=/get'>",
        ] {
            let mut h = empty();
            h.net.respond("GET", "http://portal.test/get", attachment("text/plain", "attachment", b"x"));
            h.net.respond("GET", "http://portal.test/f", ScriptedResponse::html(content));
            h.page.load_html(&format!("<iframe {sandbox} src=/f></iframe>"), "http://portal.test/");
            let (files, blocked) = downloads(&mut h);
            assert_eq!((files.len(), blocked.len()), (count, 1 - count), "{sandbox} {content}");
        }
    }
    // The policy of a document.
    let mut h = empty();
    h.net.respond("GET", "http://portal.test/f", ScriptedResponse::html("<a id=a download href='data:,x'>a</a><script>a.click()</script>").header("Content-Security-Policy", "sandbox allow-scripts"));
    h.page.navigate("http://portal.test/f");
    assert_eq!(downloads(&mut h).1.len(), 1);
}

/// A sandboxed frame cannot use another frame, or the document around it, to get a file.
#[test]
fn a_sandboxed_frame_cannot_use_another_frame() {
    let mut h = empty();
    h.net.respond("GET", "http://portal.test/get", attachment("text/plain", "attachment", b"x"));
    h.net.respond("GET", "http://portal.test/f", ScriptedResponse::html("<a id=a target=_top href='/get'>a</a><script>a.click()</script>"));
    h.page.load_html("<iframe sandbox='allow-scripts allow-top-navigation' src=/f></iframe>", "http://portal.test/");
    let (files, blocked) = downloads(&mut h);
    assert_eq!((files.len(), blocked.len()), (0, 1));
}

#[test]
fn a_page_cannot_give_files_without_an_end() {
    let mut h = harness("<p>x");
    let many = "for (let i = 0; i < 100; i++) { const a = document.createElement('a'); a.href = 'data:,' + i; a.download = i; a.click() }";
    js(&mut h, many);
    // Without an action of the user: one file.
    let (files, blocked) = downloads(&mut h);
    assert_eq!((files.len(), blocked.len()), (1, 99));
    h.click(5.0, 5.0);
    js(&mut h, many);
    assert_eq!(downloads(&mut h).0.len(), 10);
    js(&mut h, many);
    assert_eq!(downloads(&mut h).0.len(), 0);
    // A new document does not start the count again.
    h.net.respond("GET", "http://portal.test/2", ScriptedResponse::html(&format!("<script>{many}</script>")));
    js(&mut h, "location.href = '/2'");
    assert_eq!(downloads(&mut h).0.len(), 0);
    // The host navigates: one file.
    h.page.navigate("http://portal.test/2");
    assert_eq!(downloads(&mut h).0.len(), 1);
    h.page.set_download_limit(0);
    h.page.navigate("http://portal.test/2");
    assert_eq!(downloads(&mut h).0.len(), 0);
}

/// The attribute gives no bytes of another origin, and the name does not hide the type.
#[test]
fn the_blob_of_another_origin_is_not_a_file() {
    let mut h = empty();
    h.net.respond("GET", "http://other.test/f", ScriptedResponse::html("<script>onmessage = e => { const a = document.createElement('a'); a.href = e.data; a.download = 'x'; a.click() }</script>"));
    h.page.load_html("<iframe id=f src='http://other.test/f'></iframe>", "http://portal.test/");
    h.settle();
    js(&mut h, "f.contentWindow.postMessage(URL.createObjectURL(new Blob(['secret'])), '*')");
    assert_eq!(downloads(&mut h), (vec![], vec![]));
    let mut h = harness("<a id=a href='data:,x' download='photo&#x202E;gnp.exe&#10;'>a</a>");
    h.click_id("a");
    assert_eq!(downloads(&mut h).0[0].file_name, "photognp.exe");
}

/// The bytes of a file that the host did not take count in the Blob budget.
#[test]
fn the_files_of_the_host_count_in_the_blob_budget() {
    let mut h = harness("");
    h.page.set_blob_limit(1 << 20);
    js(&mut h, "var a = document.createElement('a'); a.download = 'x'; a.href = URL.createObjectURL(new Blob([new Uint8Array(400 << 10)])); a.click(); URL.revokeObjectURL(a.href); a.href = ''");
    h.page.gc();
    let files = downloads(&mut h).0;
    assert_eq!(files.len(), 1);
    let make = "try { URL.revokeObjectURL(URL.createObjectURL(new Blob([new Uint8Array(400 << 10)]))); 'ok' } catch (e) { e.name }";
    assert_eq!(js(&mut h, make), "RangeError");
    drop(files);
    h.page.gc();
    assert_eq!(js(&mut h, make), "ok");
}
