//! The `blob:` URLs of the resources of a document, and the frames with a `data:` or a `blob:` document. The expected
//! values are from Chrome. The last tests are attacks.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;
mod policies;

use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;
use policies::*;

/// A document that tells the page what it sees.
const PROBE: &str = "<!doctype html><body><script>
const say = (k, f) => { let v; try { v = f(); } catch (e) { v = '!' + e.name; } parent.postMessage(k + '=' + v, '*'); };
const kind = (s) => String(s).split(/[,\\/]/)[0];
say('origin', () => origin);
say('href', () => kind(location.href) + ' ' + location.origin + ' ' + (document.URL === location.href) + ' ' + (document.baseURI === location.href));
say('cookie', () => document.cookie);
say('referrer', () => document.referrer);
say('secure', () => isSecureContext);
say('parent', () => parent.secret);
say('storage', () => localStorage.getItem('k'));
say('link', () => { const a = document.createElement('a'); a.href = 'x'; return a.href; });
say('hash', () => { history.replaceState(1, '', location.href + '#z'); return location.hash; });
say('path', () => { history.replaceState(1, '', '/q'); return 'changed'; });
fetch('http://a.test/echo').catch(() => {});
</script>";

fn start(body: &str, files: &[(&str, ScriptedResponse)]) -> Harness {
    let html = format!("<script>var secret = 'mine', said = []; document.cookie = 'sid=1'; localStorage.setItem('k', 'v'); addEventListener('message', (e) => said.push(e.data)); const blob = (text, type) => URL.createObjectURL(new Blob([text], {{ type }}));</script>{body}");
    page("", &html, files)
}

/// Gives a new frame a URL, and waits for its `load` event. `url` is an expression.
fn frame(h: &mut Harness, url: &str, more: &str) {
    let out = eval(h, &format!("said = []; globalThis.loads = 0; globalThis.f = document.createElement('iframe'); f.onload = () => loads++; {more}; f.src = {url}; document.body.append(f); return 1"));
    assert_eq!(out, "1");
    assert_eq!(eval(h, "return loads"), "1", "{url}");
}

fn probe() -> String {
    format!("{PROBE:?}").replace("</script", "<\\/script")
}

fn blocked(h: &mut Harness) -> Vec<String> {
    h.page.take_events().into_iter().filter_map(|e| if let PageEvent::FrameBlocked { reason, .. } = e { Some(reason) } else { None }).collect()
}

fn echo(h: &Harness) -> Vec<(String, String)> {
    let names = ["cookie", "origin", "referer", "sec-fetch-site"];
    let request = h.net.requests().into_iter().rfind(|r| r.url.ends_with("/echo")).expect("the document sent its request");
    let mut out: Vec<(String, String)> = request.headers.into_iter().map(|(n, v)| (n.to_ascii_lowercase(), v)).filter(|(n, _)| names.contains(&n.as_str())).collect();
    out.sort();
    out
}

#[test]
fn the_elements_load_blob_urls() {
    let mut h = start("<div id=t></div>", &[]);
    eval(
        &mut h,
        "globalThis.got = [];
         const note = (name, el) => { el.onload = () => got.push(name); el.onerror = () => got.push(name + ' failed'); return el; };
         const svg = '<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"7\" height=\"5\"/>';
         const add = (name, tag, props) => document.body.append(Object.assign(note(name, document.createElement(tag)), props));
         globalThis.img = note('img', new Image()); img.src = blob(svg, 'image/svg+xml');
         note('missing', new Image()).src = 'blob:http://a.test/none';
         add('script', 'script', { src: blob('got.push(\"ran\")', 'text/javascript') });
         const gone = blob('got.push(\"gone ran\")', ''); add('gone', 'script', { src: gone }); URL.revokeObjectURL(gone);
         add('module', 'script', { type: 'module', src: blob('got.push(\"module \" + import.meta.url.slice(0, 5))', 'text/javascript') });
         import(blob('export const a = 3', 'text/javascript')).then((m) => got.push('import ' + m.a), (e) => got.push(e.name));
         add('link', 'link', { rel: 'stylesheet', href: blob('#t { width: 33px }', 'text/css') });",
    );
    let got = eval(&mut h, "return got.sort()");
    assert_eq!(got, r#"["gone","gone ran","img","import 3","link","missing failed","module","module blob:","ran","script"]"#);
    assert_eq!(eval(&mut h, "return [img.naturalWidth, getComputedStyle(document.getElementById('t')).width]"), r#"[7,"33px"]"#);
    // A picture of a `blob:` URL is a picture of the document: the canvas stays clean.
    assert_eq!(eval(&mut h, "const c = document.createElement('canvas').getContext('2d'); c.drawImage(img, 0, 0); return c.getImageData(0, 0, 1, 1).data.length"), "4");
    // The host gets no request for a `blob:` URL.
    assert!(requests(&h).is_empty(), "{:?}", requests(&h));
}

#[test]
fn a_frame_shows_a_blob_document_with_the_origin_of_its_maker() {
    let mut h = start("", &[(&format!("{A}/echo"), ScriptedResponse::html("x"))]);
    frame(&mut h, &format!("blob({}, 'text/html')", probe()), "");
    let said = eval(&mut h, "return said");
    assert_eq!(said, r#"["origin=http://a.test","href=blob:http: http://a.test true true","cookie=","referrer=http://a.test/","secure=false","parent=mine","storage=v","link=x","hash=#z","path=!SecurityError"]"#);
    assert_eq!(echo(&h), [("cookie".to_string(), "sid=1".to_string())]);
    assert_eq!(eval(&mut h, "return f.contentDocument.contentType"), r#""text/html""#);
    assert!(blocked(&mut h).is_empty());
}

#[test]
fn a_frame_shows_a_data_document_with_an_opaque_origin() {
    let mut h = start("", &[(&format!("{A}/echo"), ScriptedResponse::html("x"))]);
    frame(&mut h, &format!("'data:text/html,' + encodeURIComponent({})", probe()), "");
    let said = eval(&mut h, "return said");
    assert_eq!(said, r#"["origin=null","href=data:text null true true","cookie=","referrer=http://a.test/","secure=false","parent=!SecurityError","storage=null","link=x","hash=#z","path=!SecurityError"]"#);
    assert_eq!(echo(&h), [("origin".to_string(), "null".to_string())]);
    assert_eq!(eval(&mut h, "return f.contentDocument"), "null");
    assert!(blocked(&mut h).is_empty());
}

#[test]
fn a_sandbox_gives_a_blob_document_an_opaque_origin() {
    let mut h = start("", &[(&format!("{A}/echo"), ScriptedResponse::html("x"))]);
    frame(&mut h, &format!("blob({}, 'text/html')", probe()), "f.sandbox = 'allow-scripts'");
    let said = eval(&mut h, "return said");
    for part in ["origin=null", "cookie=", "parent=!SecurityError", "storage=null"] {
        assert!(said.contains(&format!("\"{part}\"")), "{part}: {said}");
    }
    assert_eq!(echo(&h), [("origin".to_string(), "null".to_string())]);
}

#[test]
fn the_type_of_a_blob_selects_the_document() {
    let mut h = start("", &[]);
    for (text, kind, shown) in [("a<b>b", "text/plain", "a<b>b"), ("{\"a\":1}", "application/json", "{\"a\":1}"), ("<i>n</i>", "text/html", "n")] {
        frame(&mut h, &format!("blob({text:?}, {kind:?})"), "");
        assert_eq!(eval(&mut h, "return f.contentDocument.body.textContent.trim()"), format!("{shown:?}"));
    }
}

#[test]
fn a_revoked_blob_url_loads_in_the_task_of_the_script_only() {
    let mut h = start("", &[]);
    frame(&mut h, "globalThis.u = blob('<p>r</p>', 'text/html')", "queueMicrotask(() => URL.revokeObjectURL(u))");
    assert_eq!(eval(&mut h, "return f.contentDocument.body.textContent"), r#""r""#);
    frame(&mut h, "u", "");
    assert_eq!(eval(&mut h, "return f.contentDocument"), "null");
    assert_eq!(blocked(&mut h), ["no document of this origin has the blob: URL"]);
    // `location` of the window works too, and the session history keeps the origin.
    eval(&mut h, "globalThis.k = document.createElement('iframe'); document.body.append(k); k.contentWindow.location = blob('<p>one</p>', 'text/html'); return 1");
    eval(&mut h, "k.contentWindow.location = 'about:blank'; return 1");
    eval(&mut h, "k.contentWindow.history.back(); return 1");
    assert_eq!(eval(&mut h, "return [k.contentDocument.body.textContent, k.contentWindow.origin]"), r#"["one","http://a.test"]"#);
}

// ---- Attacks ----

#[test]
fn a_document_of_another_origin_does_not_open_the_blob_url() {
    let other = doc("<script>addEventListener('message', (e) => { const f = document.createElement('iframe'); f.src = e.data; document.body.append(f); const i = new Image(); i.onload = () => { globalThis.leak = 1; }; i.src = e.data; });</script>");
    let mut h = start(&format!("<iframe src='{B}/x'></iframe>"), &[(&format!("{B}/x"), other)]);
    eval(&mut h, "frames[0].postMessage(blob('<svg xmlns=\"http://www.w3.org/2000/svg\"/>', 'image/svg+xml'), '*'); return 1");
    assert_eq!(eval_frame(&mut h, 0, "return [typeof leak, frames.length && frames[0]]"), r#"["undefined",null]"#);
    assert_eq!(blocked(&mut h), ["no document of this origin has the blob: URL"]);
    // The other document does not give the page a document of the origin of the page.
    eval_frame(&mut h, 0, "parent.postMessage(URL.createObjectURL(new Blob(['<script>parent.secret</' + 'script>'], { type: 'text/html' })), '*')");
    eval(&mut h, "globalThis.theirs = said[0]; return 1");
    assert!(eval(&mut h, "return theirs").starts_with("\"blob:http://b.test/"));
    frame(&mut h, "theirs", "");
    assert_eq!(eval(&mut h, "return f.contentDocument"), "null");
}

#[test]
fn a_data_document_does_not_reach_the_page() {
    let mut h = start("", &[]);
    let attack = "<script>const out = []; for (const f of [() => parent.secret = 1, () => parent.document, () => top.eval('1'), () => frameElement.id, () => document.cookie = 'a=b', () => parent.history.back()]) { try { out.push(String(f())); } catch (e) { out.push(e.name); } } parent.postMessage(out.join(), '*');</script>";
    frame(&mut h, &format!("'data:text/html,' + encodeURIComponent({})", format!("{attack:?}").replace("</script", "<\\/script")), "");
    // A cookie of a document with an opaque origin goes nowhere.
    assert_eq!(eval(&mut h, "return [secret, document.cookie, ...said]"), r#"["mine","sid=1","SecurityError,SecurityError,SecurityError,TypeError,a=b,SecurityError"]"#);
}

#[test]
fn the_policies_go_to_a_local_document() {
    for url in ["'data:text/html,' + encodeURIComponent(code)", "URL.createObjectURL(new Blob([code], { type: 'text/html' }))"] {
        let run = |policy: &str| {
            let mut h = page(policy, "", &[]);
            eval(&mut h, &format!("globalThis.said = []; addEventListener('message', (e) => said.push(e.data)); const code = '<script>parent.postMessage(1, \"*\")</' + 'script>'; const f = document.createElement('iframe'); f.src = {url}; document.body.append(f); return 1"));
            eval(&mut h, "return said")
        };
        assert_eq!(run(""), "[1]", "{url}");
        assert_eq!(run("script-src 'self'"), "[]", "{url}");
        assert_eq!(run("frame-src 'self'"), "[]", "{url}");
        assert_eq!(run("frame-src data: blob:"), "[1]", "{url}");
    }
}

#[test]
fn a_response_does_not_redirect_a_frame_to_a_local_document() {
    let to = "data:text/html,<script>parent.postMessage(1,'*')</script>";
    let mut h = start("<iframe src='/hop'></iframe>", &[(&format!("{A}/hop"), ScriptedResponse::redirect(302, to))]);
    assert_eq!(eval(&mut h, "return said"), "[]");
    assert_eq!(blocked(&mut h).len(), 1);
}

#[test]
fn the_copies_of_a_blob_for_the_elements_have_a_limit() {
    let mut h = start("", &[]);
    h.page.set_blob_limit(1_000_000);
    let peak = eval(&mut h, "const u = blob('//' + 'x'.repeat(300000), 'text/javascript'); globalThis.done = []; for (let i = 0; i < 50; i++) { const s = document.createElement('script'); s.src = u; s.onload = () => done.push(1); s.onerror = () => done.push(0); document.body.append(s); } return 1");
    assert_eq!(peak, "1");
    assert_eq!(eval(&mut h, "return [done.length, done.includes(1), done.includes(0)]"), "[50,true,true]");
    // Only the URL itself holds memory after the loads.
    assert!(h.page.blob_memory() < 700_000, "{}", h.page.blob_memory());
}

#[test]
fn a_data_style_sheet_gives_a_load_event() {
    let mut h = start("", &[]);
    eval(
        &mut h,
        "said = []; const add = (href) => { const l = document.createElement('link'); l.rel = 'stylesheet'; l.onload = () => said.push('load ' + l.sheet.cssRules.length); l.onerror = () => said.push('error'); l.href = href; document.head.append(l); };
         add('data:text/css,b{color:red}'); add(blob('i{color:red} b{}', 'text/css')); said.push('sync'); return 1",
    );
    h.settle();
    assert_eq!(eval(&mut h, "return said.sort()"), r#"["load 1","load 2","sync"]"#);
}

#[test]
fn the_events_of_a_local_request_come_after_the_script() {
    let mut h = start("", &[]);
    eval(
        &mut h,
        "said = []; const go = (name, url) => { const x = new XMLHttpRequest(); x.open('GET', url); x.send(); said.push(name + ' ' + x.readyState); x.onload = () => said.push(name + ' load ' + x.responseText); x.onerror = () => said.push(name + ' error'); return x; };
         go('data', 'data:text/plain,one'); go('blob', blob('two', 'text/plain')); go('none', 'blob:http://a.test/none');
         const left = go('left', 'data:,three'); left.abort(); Promise.resolve().then(() => said.push('microtask')); return 1",
    );
    h.settle();
    assert_eq!(
        eval(&mut h, "return said.join(', ')"),
        r#""data 1, blob 1, none 1, left 1, microtask, data load one, blob load two, none error""#
    );
    // A synchronous request has its result after `send()`.
    assert_eq!(eval(&mut h, "const x = new XMLHttpRequest(); x.open('GET', 'data:,four', false); x.send(); return [x.readyState, x.responseText]"), r#"[4,"four"]"#);
}

#[test]
fn the_value_of_an_attribute_has_no_angle_bracket_in_html_text() {
    let mut h = start("<p id=p></p>", &[]);
    let out = eval(&mut h, "const p = document.getElementById('p'); p.title = '<b> & \"'; p.textContent = '\"<'; return [p.outerHTML, new XMLSerializer().serializeToString(p).includes('title=\"&lt;b&gt; &amp; &quot;\"')]");
    assert_eq!(out, r#"["<p id=\"p\" title=\"&lt;b&gt; &amp; &quot;\">\"&lt;</p>",true]"#);
}
