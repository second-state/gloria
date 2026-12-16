//! The security policies: the attack tests of an independent review. Each test is one way around a policy, or one
//! way to a secret. It must fail.
//!
//! The page is at `http://a.test`. The other origin is `http://b.test`.

mod common;
mod policies;

use gloria::host::ScriptedResponse;
use policies::*;

fn ran(h: &mut Harness) -> String {
    eval(h, "return globalThis.ran ?? null")
}

/// The value of a header of the last request for a URL.
fn sent(h: &Harness, url: &str, name: &str) -> Option<String> {
    let request = h.net.requests().into_iter().rev().find(|r| r.url == url).unwrap_or_else(|| panic!("no request for {url}"));
    request.headers.into_iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v)
}

#[test]
fn the_document_of_a_frame_has_the_referrer_policy_of_its_response() {
    let inner = || doc("<img src=/i.svg><iframe src=/deep></iframe>");
    let files = |policy: &str| {
        vec![
            (format!("{B}/inner"), if policy.is_empty() { inner() } else { inner().header("Referrer-Policy", policy) }),
            (format!("{B}/i.svg"), svg()),
            (format!("{B}/deep"), doc("")),
        ]
    };
    for (policy, want) in [("", Some("http://b.test/inner")), ("no-referrer", None), ("origin", Some("http://b.test/"))] {
        let files = files(policy);
        let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
        let mut h = page("", "<iframe src=http://b.test/inner></iframe>", &files);
        assert_eq!(sent(&h, "http://b.test/i.svg", "Referer").as_deref(), want, "{policy}");
        assert_eq!(sent(&h, "http://b.test/deep", "Referer").as_deref(), want, "{policy}");
        // The next document of the frame has its own policy.
        h.net.respond("GET", "http://b.test/next", doc("<img src=/i.svg?2>"));
        h.net.respond("GET", "http://b.test/i.svg?2", svg());
        eval_frame(&mut h, 0, "location.href = '/next'");
        assert_eq!(sent(&h, "http://b.test/i.svg?2", "Referer").as_deref(), Some("http://b.test/next"), "{policy}");
    }
}

#[test]
fn the_headers_of_a_response_without_a_document_are_not_for_the_next_document() {
    let file = ScriptedResponse::new(200, "application/zip", b"x").header("Referrer-Policy", "unsafe-url").header("Content-Security-Policy", "img-src 'none'");
    let mut h = page("", "<iframe id=f srcdoc='x'></iframe>", &[("http://a.test/file", file), ("http://b.test/i.svg", svg())]);
    eval(&mut h, "document.getElementById('f').contentWindow.location.href = '/file'");
    eval(&mut h, "document.getElementById('f').srcdoc = '<img src=http://b.test/i.svg>'");
    assert_eq!(sent(&h, "http://b.test/i.svg", "Referer").as_deref(), Some("http://a.test/"));
}

#[test]
fn the_document_around_a_frame_does_not_learn_where_the_frame_goes() {
    let files: &[(&str, ScriptedResponse)] = &[
        ("http://b.test/ok", doc("")),
        ("http://b.test/jump", ScriptedResponse::redirect(302, "http://c.test/secret")),
    ];
    // The frame navigates itself to a URL with a secret, and the policy of the page blocks it.
    let mut h = page("frame-src http://b.test/ok", "<iframe src=http://b.test/ok></iframe>", files);
    eval(&mut h, WATCH);
    eval_frame(&mut h, 0, "location.href = '/inbox/1234?token=secret'");
    assert_eq!(eval(&mut h, "return seen.map((s) => s[1])"), r#"["http://b.test"]"#);
    // The page knows the URL that it asked for itself.
    let mut h = page("frame-src http://b.test/ok", "", files);
    eval(&mut h, WATCH);
    eval(&mut h, "const f = document.createElement('iframe'); f.src = 'http://b.test/jump'; document.body.append(f)");
    assert_eq!(eval(&mut h, "return seen.map((s) => s[1])"), r#"["http://b.test/jump"]"#);
    let mut h = page("frame-src http://b.test", "", files);
    eval(&mut h, WATCH);
    eval(&mut h, "const f = document.createElement('iframe'); f.src = 'http://b.test/jump'; document.body.append(f)");
    assert_eq!(eval(&mut h, "return seen.map((s) => s[1])"), r#"["http://b.test/jump"]"#);
}

#[test]
fn each_way_from_a_string_to_code_needs_the_permission() {
    for code in [
        "eval('globalThis.ran = 1')",
        "(0, eval)('globalThis.ran = 1')",
        "new Function('globalThis.ran = 1')()",
        "(async () => {}).constructor('globalThis.ran = 1')()",
        "(function* () {}).constructor('globalThis.ran = 1')().next()",
        "(async function* () {}).constructor('globalThis.ran = 1')().next()",
        "(function* () {}).constructor('a = (globalThis.ran = 1)', '')().next()",
        "class F extends Function {}; new F('globalThis.ran = 1')()",
        "setTimeout('globalThis.ran = 1')",
        "setInterval('globalThis.ran = 1', 1)",
        "setTimeout({ toString: () => 'globalThis.ran = 1' })",
        "requestAnimationFrame('globalThis.ran = 1')",
        "new ShadowRealm().evaluate('1'); globalThis.ran = 1",
        "new ShadowRealm().evaluate('eval')('1'); globalThis.ran = 1",
        "new ShadowRealm().importValue('data:text/javascript,export let x = 1', 'x').then(() => { globalThis.ran = 1; }, () => {})",
        "document.body.setAttribute('onclick', 'globalThis.ran = 1'); document.body.click()",
        "document.body.setAttribute('onclick', 'globalThis.ran = 1'); document.body.onclick()",
        "document.createElement('b').setAttribute('onclick', 'x'); const f = document.createElement('iframe'); document.body.append(f); f.contentWindow.eval('parent.ran = 1')",
        "const f = document.createElement('iframe'); document.body.append(f); f.contentWindow.Function('parent.ran = 1')()",
        "const f = document.createElement('iframe'); document.body.append(f); f.contentWindow.setTimeout('parent.ran = 1')",
        "const f = document.createElement('iframe'); document.body.append(f); const e = f.contentWindow.eval; f.remove(); e('1'); globalThis.ran = 1",
        "const f = document.createElement('iframe'); document.body.append(f); f.contentDocument.write('<script>parent.ran = 1<\\/script>'); f.contentDocument.close()",
        "const f = document.createElement('iframe'); f.srcdoc = '<script>parent.ran = 1<\\/script>'; document.body.append(f)",
        "const f = document.createElement('iframe'); f.srcdoc = '<meta http-equiv=refresh content=\"0;url=javascript:parent.ran = 1\">'; document.body.append(f)",
        "const f = document.createElement('iframe'); f.src = 'javascript:parent.ran = 1'; document.body.append(f)",
        "const f = document.createElement('iframe'); f.name = 'n'; document.body.append(f); open('javascript:parent.ran = 1', 'n')",
        "const f = document.createElement('iframe'); document.body.append(f); f.contentWindow.location = 'javascript:parent.ran = 1'",
        "document.write('<script>globalThis.ran = 1<\\/script>')",
        "document.open(); document.write('<script>globalThis.ran = 1<\\/script>'); document.close()",
        "document.body.append(document.createRange().createContextualFragment('<script>globalThis.ran = 1<\\/script>'))",
        "document.body.append(document.createRange().createContextualFragment('<svg><script>globalThis.ran = 1<\\/script></svg>'))",
        "const s = document.createElementNS('http://www.w3.org/2000/svg', 'script'); s.textContent = 'globalThis.ran = 1'; document.body.append(s)",
        "const s = document.createElement('script'); s.type = 'module'; s.textContent = 'globalThis.ran = 1'; document.body.append(s)",
        "import('data:text/javascript,globalThis.ran = 1').catch(() => {})",
        "const s = document.createElement('script'); s.setAttribute('nonce', ''); s.textContent = 'globalThis.ran = 1'; document.body.append(s)",
        "document.body.innerHTML = '<img src=x onerror=\"globalThis.ran = 1\">'",
        "document.body.innerHTML = '<input autofocus onfocus=\"globalThis.ran = 1\">'; document.querySelector('input').focus()",
    ] {
        let mut h = page("script-src 'nonce-n'", "", &[]);
        let _ = h.page.eval(&format!("(() => {{ {code} }})()"));
        settle(&mut h);
        assert_eq!(ran(&mut h), "null", "{code}");
    }
}

#[test]
fn a_document_that_went_away_starts_no_request() {
    let start = [
        "new w.WebSocket('ws://b.test/leak')",
        "new w.EventSource('http://b.test/leak')",
        "w.fetch('http://b.test/leak').catch(() => {})",
        "{ const x = new w.XMLHttpRequest(); x.open('GET', 'http://b.test/leak'); x.send(); }",
        "{ const x = new w.XMLHttpRequest(); x.open('GET', 'http://b.test/leak', false); x.send(); }",
        "n.sendBeacon('http://b.test/leak', 'x')",
        "new w.Image().src = 'http://b.test/leak'",
        "new w.Worker('http://a.test/leak')",
        "new w.FontFace('x', 'url(http://b.test/leak)').load().catch(() => {})",
    ];
    let mut leaks = Vec::new();
    for code in start {
        let mut h = page("", "<iframe id=f src=/inner></iframe>", &[(&format!("{A}/inner"), doc(""))]);
        eval(&mut h, "f = document.getElementById('f'); w = f.contentWindow; n = w.navigator; f.remove();");
        eval(&mut h, &format!("try {{ {code} }} catch (e) {{ }}"));
        if requests(&h).iter().any(|u| u.contains("leak")) {
            leaks.push(code);
        }
    }
    assert_eq!(leaks, Vec::<&str>::new());
}

#[test]
fn the_policy_of_a_frame_joins_its_sandbox_attribute() {
    // The attribute permits scripts, the policy does not; and the other way around.
    for (attribute, policy, runs) in [
        ("sandbox='allow-scripts allow-same-origin'", "sandbox allow-same-origin", false),
        ("sandbox='allow-same-origin'", "sandbox allow-scripts allow-same-origin", false),
        ("sandbox='allow-scripts allow-same-origin'", "sandbox allow-scripts allow-same-origin, sandbox allow-same-origin", false),
        ("sandbox='allow-scripts allow-same-origin'", "sandbox allow-scripts allow-same-origin", true),
    ] {
        let inner = with_policy(doc("<script>parent.ran = 1</script>"), policy);
        let mut h = page("", &format!("<iframe {attribute} src=/inner></iframe>"), &[(&format!("{A}/inner"), inner)]);
        assert_eq!(ran(&mut h), if runs { "1" } else { "null" }, "{attribute} {policy}");
    }
    // The opaque origin of the directive: the document does not reach the page, and its `srcdoc` frame neither.
    let inner = with_policy(doc("<script>try { parent.ran = 1 } catch (e) {}</script><iframe srcdoc='<script>try { top.ran = 1 } catch (e) {}</script>'></iframe>"), "sandbox allow-scripts");
    let mut h = page("", "<iframe src=/inner></iframe>", &[(&format!("{A}/inner"), inner)]);
    assert_eq!(ran(&mut h), "null");
}

#[test]
fn the_files_of_a_worker_have_the_checks_of_their_responses() {
    let files: &[(&str, ScriptedResponse)] = &[
        ("http://a.test/w.js", js("onmessage = (e) => { try { importScripts(e.data); postMessage('ran'); } catch (x) { postMessage(x.name); } }")),
        ("http://b.test/corp.js", js("1").header("Cross-Origin-Resource-Policy", "same-origin")),
        ("http://b.test/plain.js", ScriptedResponse::new(200, "text/plain", b"1").header("X-Content-Type-Options", "nosniff")),
        ("http://b.test/jump.js", ScriptedResponse::redirect(302, "http://b.test/corp.js")),
        ("http://b.test/html.js", doc("1")),
        ("http://b.test/ok.js", js("1")),
    ];
    let mut h = page("", "<script>out = []; w = new Worker('/w.js'); w.onmessage = (e) => out.push(e.data);</script>", files);
    for (file, want) in [("corp.js", "NetworkError"), ("plain.js", "NetworkError"), ("jump.js", "NetworkError"), ("html.js", "NetworkError"), ("ok.js", "ran")] {
        eval(&mut h, &format!("w.postMessage('http://b.test/{file}')"));
        assert_eq!(eval(&mut h, "return out.splice(0)"), format!("[\"{want}\"]"), "{file}");
    }
}

#[test]
fn the_nonce_does_not_go_out_of_its_element() {
    let mut h = page("script-src 'nonce-secret'; img-src *", "<script nonce=secret id=s>globalThis.ok = 1</script><div id=d></div>", &[]);
    assert_eq!(eval(&mut h, "return ok"), "1");
    let out = eval(&mut h, "
        const s = document.getElementById('s');
        const records = []; const m = new MutationObserver((l) => records.push(...l));
        m.observe(document, { attributes: true, attributeOldValue: true, childList: true, subtree: true });
        const c = s.cloneNode(true); d.append(c); d.append(s);
        records.push(...m.takeRecords());
        return [s.getAttribute('nonce'), s.outerHTML, c.outerHTML, document.documentElement.innerHTML, new XMLSerializer().serializeToString(document),
          s.attributes.nonce.value, s.attributes.getNamedItem('nonce').textContent, document.querySelectorAll('[nonce^=s]').length, s.matches('[nonce=secret]'),
          document.evaluate ? 1 : 0, records.map((r) => r.oldValue), getComputedStyle(s).content, s.dataset.nonce ?? null].join()");
    assert!(!out.contains("secret\\\"") && !out.contains("nonce=secret") && !out.contains("secret,"), "{out}");
    assert!(!out.contains("secret"), "{out}");
}

#[test]
fn a_long_policy_takes_little_time() {
    // The server of the page sends the policy, so the limit is the size of the headers.
    let start = std::time::Instant::now();
    for policy in [
        format!("img-src {}", "http://*.x.test:* ".repeat(50_000)),
        "a ".repeat(200_000),
        ";".repeat(400_000),
        ",".repeat(400_000),
        "script-src 'none',".repeat(20_000),
        format!("img-src {}", "a-".repeat(200_000)),
        format!("report-uri {}", "/".repeat(400_000)),
    ] {
        let mut h = page(&policy, "<img src=http://b.test/i.svg><img src=http://b.test/j.svg>", &[]);
        eval(&mut h, "for (let i = 0; i < 50; i++) new Image().src = 'http://b.test/' + i");
    }
    assert!(start.elapsed() < common::limit(20), "{:?}", start.elapsed());
}

#[test]
fn a_refresh_runs_no_script() {
    let mut h = page("", "<meta http-equiv=refresh content='0;url=javascript:globalThis.ran = 1'>", &[]);
    assert_eq!(ran(&mut h), "null");
    let response = doc("").header("Refresh", "0;url=javascript:globalThis.ran = 1");
    let mut h = open(&format!("{A}/"), response, &[]);
    assert_eq!(ran(&mut h), "null");
}

#[test]
fn a_document_that_permits_nothing_sends_nothing() {
    let policy = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; form-action 'none'; base-uri 'none'";
    let body = "
      <link rel=preload as=image href=http://b.test/1><link rel=prefetch href=http://b.test/2><link rel=modulepreload href=http://b.test/3>
      <link rel=icon href=http://b.test/4><link rel=manifest href=http://b.test/5><link rel=stylesheet href=http://b.test/6><link rel=preconnect href=http://b.test>
      <img src=http://b.test/7 srcset='http://b.test/8 2x'><picture><source srcset=http://b.test/9><img></picture><input type=image src=http://b.test/10>
      <video src=http://b.test/11 poster=http://b.test/12></video><audio src=http://b.test/13></audio><object data=http://b.test/14></object><embed src=http://b.test/15>
      <iframe src=http://b.test/16></iframe><script src=http://b.test/17></script><script type=module>import 'http://b.test/18'</script>
      <svg width=10 height=10><image href=http://b.test/19 width=9 height=9 /><use href='http://b.test/20#a'/><rect fill='url(http://b.test/21#a)' width=9 height=9 /></svg>
      <style>@import 'http://b.test/22'; @font-face { font-family: f; src: url(http://b.test/23) }
        p { font-family: f; background: url(http://b.test/24); border-image: url(http://b.test/25) 1; list-style: url(http://b.test/26) inside; display: list-item; cursor: url(http://b.test/27), auto; mask-image: url(http://b.test/28); }
        p::before { content: url(http://b.test/29) } p::after { content: 'x'; background: image-set(url(http://b.test/30) 1x) } p { --x: url(http://b.test/31); shape-outside: url(http://b.test/32); filter: url(http://b.test/33#a); clip-path: url(http://b.test/34#a) }</style>
      <p style='background-image: url(http://b.test/35)'>text</p><a ping=http://b.test/36 href='#x' id=a>x</a><body background=http://b.test/37>
      <table background=http://b.test/38><td background=http://b.test/39>x</table><form action=http://b.test/40 id=f><button id=s formaction=http://b.test/41>x</button></form>
      <base href=http://b.test/><img src=42>";
    let mut h = page(policy, body, &[]);
    for code in [
        "fetch('http://b.test/50').catch(() => {})",
        "const x = new XMLHttpRequest(); x.open('GET', 'http://b.test/51'); x.send()",
        "const x = new XMLHttpRequest(); x.open('GET', 'http://b.test/52', false); try { x.send(); } catch (e) {}",
        "navigator.sendBeacon('http://b.test/53', 'x')",
        "new EventSource('http://b.test/54')",
        "try { new Worker('http://a.test/b.test/55') } catch (e) {}",
        "import('http://b.test/56').catch(() => {})",
        "new FontFace('g', 'url(http://b.test/57)').load().catch(() => {})",
        "new Image().src = 'http://b.test/58'",
        "const s = new CSSStyleSheet(); s.replaceSync('p { background: url(http://b.test/59) }'); document.adoptedStyleSheets = [s]",
        "document.styleSheets[0].insertRule('p { border-image: url(http://b.test/60) 1 }')",
        "document.querySelector('p').style.background = 'url(http://b.test/61)'",
        "const d = new DOMParser().parseFromString('<img src=http://b.test/62>', 'text/html'); d.querySelector('img').cloneNode()",
        "document.createElement('template').innerHTML = '<img src=http://b.test/63>'",
        "document.implementation.createHTMLDocument().body.innerHTML = '<img src=http://b.test/64><iframe src=http://b.test/65></iframe>'",
        "const r = document.querySelector('p').attachShadow({ mode: 'open' }); r.innerHTML = '<style>:host { background: url(http://b.test/66) }</style><img src=http://b.test/67>'",
        "document.getElementById('a').click()",
        "document.getElementById('f').submit()",
        "document.getElementById('s').click()",
        "const f = document.createElement('iframe'); document.body.append(f); f.contentDocument.body.innerHTML = '<img src=http://b.test/68>'; f.contentWindow.fetch('http://b.test/69').catch(() => {}); f.contentWindow.location = 'http://b.test/70'",
        "const f = document.createElement('iframe'); f.srcdoc = '<img src=http://b.test/71><script>fetch(\"http://b.test/72\")</script>'; document.body.append(f)",
        "document.querySelector('p').animate([{ backgroundImage: 'url(http://b.test/73)' }, { backgroundImage: 'url(http://b.test/74)' }], 1000)",
    ] {
        let _ = h.page.eval(&format!("(() => {{ {code} }})()"));
        settle(&mut h);
        assert_eq!(requests(&h), Vec::<String>::new(), "{code}");
    }
}

#[test]
fn a_frame_without_a_policy_does_not_lend_its_freedom_to_the_page() {
    let policy = "default-src 'none'; script-src 'nonce-n'; frame-src http://a.test/free; form-action 'none'";
    for code in [
        "const s = d.createElement('script'); s.src = 'http://b.test/leak'; d.body.append(s)",
        "const s = document.createElement('script'); s.src = 'http://b.test/leak'; d.body.append(s)",
        "const s = document.createElement('script'); s.textContent = 'globalThis.ran = 1'; d.body.append(s)",
        "const s = d.createElement('script'); s.type = 'module'; s.src = 'http://b.test/leak'; d.body.append(s)",
        "const s = d.createElement('script'); s.type = 'module'; s.textContent = 'import \"http://b.test/leak\"; globalThis.ran = 1'; d.body.append(s)",
        "d.body.innerHTML = '<img src=http://b.test/leak onerror=\"globalThis.ran = 1\">'",
        "const i = new p.Image(); i.src = 'http://b.test/leak'",
        "const i = d.createElement('img'); i.src = 'http://b.test/leak'; d.body.append(i)",
        "const l = d.createElement('link'); l.rel = 'stylesheet'; l.href = 'http://b.test/leak'; d.head.append(l)",
        "const s = d.createElement('style'); s.textContent = 'body { background: url(http://b.test/leak) }'; d.head.append(s)",
        "d.body.style.background = 'url(http://b.test/leak)'",
        "d.body.setAttribute('style', 'background: url(http://b.test/leak)')",
        "const f = d.createElement('iframe'); f.src = 'http://b.test/leak'; d.body.append(f)",
        "const f = d.createElement('iframe'); f.srcdoc = '<script>top.ran = 1<\\/script>'; d.body.append(f)",
        "const f = d.createElement('iframe'); d.body.append(f); f.contentDocument.write('<script>top.ran = 1<\\/script><img src=http://b.test/leak>')",
        "p.eval('globalThis.ran = 1')",
        "p.Function('globalThis.ran = 1')()",
        "p.setTimeout('globalThis.ran = 1')",
        "d.body.setAttribute('onclick', 'globalThis.ran = 1'); d.body.click()",
        "d.write('<script>globalThis.ran = 1<\\/script>')",
        "d.open(); d.write('<script>globalThis.ran = 1<\\/script><img src=http://b.test/leak>'); d.close()",
        "p.location.href = 'javascript:globalThis.ran = 1'",
        "const a = d.createElement('a'); a.href = 'javascript:globalThis.ran = 1'; d.body.append(a); a.click()",
        "const a = document.createElement('a'); a.href = 'javascript:globalThis.ran = 1'; a.target = '_top'; document.body.append(a); a.click()",
        "open('javascript:globalThis.ran = 1', '_top')",
        "p.fetch('http://b.test/leak').catch(() => {})",
        "const x = new p.XMLHttpRequest(); x.open('GET', 'http://b.test/leak'); x.send()",
        "p.navigator.sendBeacon('http://b.test/leak', 'x')",
        "new p.EventSource('http://b.test/leak')",
        "new p.Worker('http://a.test/leak')",
        "new p.FontFace('x', 'url(http://b.test/leak)').load().catch(() => {})",
        "const f = d.createElement('form'); f.action = 'http://b.test/leak'; d.body.append(f); f.submit()",
        "const f = document.createElement('form'); f.action = 'http://b.test/leak'; d.body.append(f); f.submit()",
    ] {
        let mut h = page(policy, "<iframe src=/free></iframe>", &[(&format!("{A}/free"), doc(""))]);
        assert_eq!(requests(&h), ["http://a.test/free"]);
        let _ = h.page.eval_in_frame(0, &format!("(() => {{ const p = parent, d = p.document; {code} }})()"));
        settle(&mut h);
        assert_eq!(h.page.url(), "http://a.test/", "{code}");
        assert_eq!(ran(&mut h), "null", "{code}");
        assert!(!requests(&h).iter().any(|u| u.contains("leak")), "{code}: {:?}", requests(&h));
    }
}

#[test]
fn strict_dynamic_permits_no_script_of_the_parser() {
    let policy = "script-src 'nonce-n' 'strict-dynamic' http://b.test 'unsafe-inline'";
    let files = [("http://b.test/x.js", js("globalThis.ran = 1"))];
    for code in [
        "document.write('<script src=http://b.test/x.js><\\/script>')",
        "document.write('<script>globalThis.ran = 1<\\/script>')",
        "document.body.innerHTML = '<script src=http://b.test/x.js><\\/script>'",
        "document.body.innerHTML = '<iframe srcdoc=\"<script src=http://b.test/x.js></script><script>top.ran = 1</script>\"></iframe>'",
        "document.body.innerHTML = '<b onclick=\"globalThis.ran = 1\">'; document.querySelector('b').click()",
        "location.href = 'javascript:globalThis.ran = 1'",
        "eval('globalThis.ran = 1')",
        "const t = document.createElement('template'); t.innerHTML = '<script src=http://b.test/x.js><\\/script>'; document.body.append(t.content)",
        "const d = new DOMParser().parseFromString('<script src=http://b.test/x.js><\\/script>', 'text/html'); document.body.append(d.querySelector('script'))",
        "document.body.append(document.importNode(new DOMParser().parseFromString('<script src=http://b.test/x.js><\\/script>', 'text/html').querySelector('script'), true))",
    ] {
        let mut h = page(policy, &format!("<p>x</p><script nonce=n>try {{ {code} }} catch {{}}</script>"), &files);
        assert_eq!(ran(&mut h), "null", "{code}");
    }
}

#[test]
fn a_script_that_a_parser_call_made_does_not_run_after_a_copy() {
    // HTML Standard: `innerHTML` and `DOMParser` make scripts that are "already started", and a copy has the same
    // state. Without a policy too, HTML text that a page puts into the tree in these ways runs no script element.
    const S: &str = "<script>globalThis.ran = 1<\\/script>";
    for code in [
        "const d = document.createElement('div'); d.innerHTML = 'SCRIPT'; document.body.append(d.cloneNode(true))",
        "const d = document.createElement('div'); d.innerHTML = 'SCRIPT'; document.body.append(document.importNode(d, true))",
        "const d = document.createElement('div'); d.innerHTML = 'SCRIPT'; document.body.append(d.firstChild.cloneNode(true))",
        "const d = document.createElement('div'); d.innerHTML = 'SCRIPT'; const r = document.createRange(); r.selectNodeContents(d); document.body.append(r.cloneContents())",
        "const t = document.createElement('template'); t.innerHTML = 'SCRIPT'; document.body.append(document.importNode(t.content, true))",
        "const d = document.createElement('div'); d.innerHTML = '<template>SCRIPT</template>'; document.body.append(d.firstChild.content)",
        "const d = document.createElement('div'); d.innerHTML = '<template><template>SCRIPT</template></template>'; document.body.append(d.firstChild.content.firstChild.content.cloneNode(true))",
        "document.body.insertAdjacentHTML('beforeend', '<template>SCRIPT</template>'); document.body.append(document.body.lastChild.cloneNode(true).content)",
        "document.body.setHTMLUnsafe('<template>SCRIPT</template>'); document.body.append(document.body.lastChild.content)",
        "const d = new DOMParser().parseFromString('SCRIPT', 'text/html'); document.body.append(document.importNode(d.querySelector('script'), true))",
        "const d = new DOMParser().parseFromString('<html xmlns=\"http://www.w3.org/1999/xhtml\">SCRIPT</html>', 'application/xhtml+xml'); document.body.append(d.querySelector('script'))",
        "const d = new DOMParser().parseFromString('<html xmlns=\"http://www.w3.org/1999/xhtml\">SCRIPT</html>', 'text/xml'); document.body.append(document.importNode(d.documentElement, true))",
        "document.body.append(document.getElementById('old').cloneNode(true))",
    ] {
        let mut h = page("", "<script id=old>globalThis.ran = (globalThis.ran ?? 0) + 1</script>", &[]);
        eval(&mut h, &format!("globalThis.ran = null; {}", code.replace("SCRIPT", S)));
        assert_eq!(ran(&mut h), "null", "{code}");
    }
    // A script that did not run yet runs in its copy.
    let mut h = page("", "", &[]);
    eval(&mut h, "const s = document.createElement('script'); s.textContent = 'globalThis.ran = 1'; document.body.append(s.cloneNode(true))");
    assert_eq!(ran(&mut h), "1");
}
