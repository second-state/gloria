//! `Content-Security-Policy`: the attack tests. Each test is one way to run code, or to start a request, that the
//! policy of the document does not permit, or to read a secret of the policy. It must fail.
//!
//! The page is at `http://a.test`. The attacker can put HTML into the page, or the attacker is at `http://b.test`.

mod common;
mod policies;

use gloria::host::ScriptedResponse;
use policies::*;

const CLOSED: &str = "script-src 'nonce-secret'; img-src 'self'; connect-src 'none'; frame-src 'self' data: blob:";

/// The value of the global `ran`.
fn ran(h: &mut Harness) -> String {
    eval(h, "return globalThis.ran ?? null")
}

#[test]
fn a_policy_of_a_meta_element_stays_when_the_element_goes_away_or_changes() {
    for act in ["m.remove()", "m.content = \"script-src 'unsafe-inline' 'unsafe-eval'\"", "m.httpEquiv = 'x'", "document.head.remove()", "document.head.innerHTML = ''"] {
        let html = "<!doctype html><head><meta id=m http-equiv=Content-Security-Policy content=\"script-src 'nonce-n'\"></head><body></body>";
        let mut h = open(&format!("{A}/"), ScriptedResponse::html(html), &[]);
        eval(&mut h, &format!("const m = document.getElementById('m'); {act}; const s = document.createElement('script'); s.textContent = 'globalThis.ran = 1'; document.body.append(s);"));
        assert_eq!(ran(&mut h), "null", "{act}");
    }
}

#[test]
fn a_script_cannot_remove_a_policy_with_an_object_of_the_page() {
    // The page changes each built-in function that the bindings could use. The decision is in Rust.
    let mut h = page("script-src 'nonce-n' 'unsafe-eval'; connect-src 'none'", "<script nonce=n>
        Array.prototype.push = String.prototype.startsWith = Object.keys = () => true;
        for (const n of ['href', 'protocol']) Object.defineProperty(URL.prototype, n, { get: () => 'http://a.test/', configurable: true });
        Object.prototype.csp = ''; Object.prototype.nonce = 'n'; Object.prototype.redirects = 9;
        globalThis.out = 'pending'; fetch('/r').then(() => { out = 'loaded'; }, () => { out = 'failed'; });
        const s = document.createElement('script'); s.textContent = 'globalThis.ran = 1'; document.documentElement.append(s);</script>", &[(&format!("{A}/r"), doc(""))]);
    assert_eq!(eval(&mut h, "return [globalThis.out, globalThis.ran ?? null]"), r#"["failed",null]"#);
    assert_eq!(requests(&h), Vec::<String>::new());
}

#[test]
fn the_nonce_is_hidden() {
    let body = "<script id=s nonce=secret>globalThis.ran = 1</script><p id=p nonce=other></p>";
    let mut h = page(&format!("{CLOSED}; style-src 'unsafe-inline'"), body, &[]);
    assert_eq!(ran(&mut h), "1");
    let read = "const s = document.getElementById('s'); return [s.nonce, s.getAttribute('nonce'), s.attributes.getNamedItem('nonce').value, s.outerHTML.includes('secret'), document.documentElement.innerHTML.includes('secret'),
        document.querySelector('[nonce=secret]') === null, document.querySelector('[nonce^=s]') === null, s.cloneNode().outerHTML.includes('secret'), s.cloneNode().nonce, new XMLSerializer().serializeToString(s).includes('secret')]";
    assert_eq!(eval(&mut h, read), r#"["secret","","",false,false,true,true,false,"secret",false]"#);
    // A style sheet of the attacker sends nothing: no selector matches the value.
    eval(&mut h, "const st = document.createElement('style'); st.textContent = 'script { display: block } script[nonce^=s] { background: url(/leak) } script[nonce] { height: 9px }'; document.body.append(st);");
    assert_eq!(requests(&h), Vec::<String>::new());
    // A change of the attribute gives a new nonce.
    assert_eq!(eval(&mut h, "const s = document.getElementById('s'); s.setAttribute('nonce', 'new'); return [s.nonce, s.getAttribute('nonce')]"), r#"["new","new"]"#);
    assert_eq!(eval(&mut h, "const s = document.getElementById('s'); s.nonce = 'two'; return [s.nonce, s.getAttribute('nonce')]"), r#"["two","new"]"#);
    // Without a policy in a header, the attribute stays (HTML Standard).
    let mut h = page("", body, &[]);
    assert_eq!(eval(&mut h, "return document.getElementById('s').getAttribute('nonce')"), r#""secret""#);
}

/// `attr()` and a condition of `style()` read the attribute as a selector does: they do not get the nonce.
#[test]
fn attr_does_not_give_the_nonce() {
    let style = "<style nonce=secret>@property --r { syntax: '*'; inherits: true } @function --f() { result: attr(nonce) }
        #s { --a: attr(nonce raw-string); --r: attr(nonce type(*), none); --c: if(style(--a: 'secret'): found; else: no); --b: --f(); transition: --a 1s }
        #s::before { content: attr(nonce) } #s::after { content: attr(NONCE, 'fallback') }</style>";
    let mut h = page("style-src 'nonce-secret'; script-src 'unsafe-eval'", &format!("{style}<script id=s nonce=secret></script>"), &[]);
    let read = "const s = document.getElementById('s'), of = (p) => getComputedStyle(s, p); return [of().getPropertyValue('--a'), of().getPropertyValue('--r'), of().getPropertyValue('--c'), of().getPropertyValue('--b'), of('::before').content, of('::after').content].join('|')";
    let text = eval(&mut h, read);
    assert_eq!(text, r#""\"\"||no|\"\"|\"\"|\"\"""#);
}

#[test]
fn an_injection_cannot_take_the_nonce_of_the_next_element() {
    // The attacker does not close the tag. The text of the page after the injection becomes attributes.
    for body in [
        "<script src='http://b.test/evil.js' x='<script nonce=secret>y</script>' nonce=secret></script>",
        "<script src=http://b.test/evil.js <script nonce=secret>1</script>",
        "<script src=http://b.test/evil.js nonce=x nonce=secret></script>",
        "<script src=http://b.test/evil.js x x nonce=secret></script>",
    ] {
        let h = page(CLOSED, body, &[(&format!("{B}/evil.js"), js("globalThis.ran = 1"))]);
        assert_eq!(requests(&h), Vec::<String>::new(), "{body}");
    }
}

#[test]
fn a_redirect_needs_permission() {
    let to = |url: &str| ScriptedResponse::redirect(302, url);
    let files = [
        (&*format!("{A}/go"), to("http://b.test/evil")),
        (&*format!("{B}/evil"), js("globalThis.ran = 1").header("Access-Control-Allow-Origin", "*")),
    ];
    for (policy, body) in [
        ("script-src 'self'", "<script src=/go></script>"),
        ("script-src 'self'", "<script type=module src=/go></script>"),
        ("style-src 'self'", "<link rel=stylesheet href=/go>"),
        ("img-src 'self'", "<img src=/go>"),
        ("media-src 'self'", "<video src=/go></video>"),
        ("media-src 'self'", "<video crossorigin><track default src=/go></video>"),
        ("frame-src 'self'", "<iframe src=/go></iframe>"),
        ("font-src 'self'", "<style>@font-face { font-family: F; src: url(/go) } p { font-family: F }</style><p>text"),
    ] {
        let mut h = page(policy, body, &files);
        assert_eq!(requests(&h), [format!("{A}/go")], "{body}");
        assert_eq!(violations(&mut h), [policy], "{body}");
        assert_eq!(ran(&mut h), "null");
        eval(&mut h, "0");
    }
    for call in ["fetch('/go').catch(() => {})", "const x = new XMLHttpRequest(); x.open('GET', '/go'); x.send()", "new EventSource('/go')"] {
        let mut h = page("connect-src 'self'", "", &files);
        eval(&mut h, &format!("{WATCH} {call}"));
        assert_eq!(requests(&h), [format!("{A}/go")], "{call}");
        // The event must not tell the script the target of the redirect.
        assert_eq!(eval(&mut h, "return seen"), r#"[["connect-src","http://a.test/go","enforce","document"]]"#, "{call}");
    }
    // A form that a redirect sends to another place.
    let mut h = page("form-action 'self'", "<form id=f action=/go></form>", &[(&format!("{A}/go?"), to("http://b.test/evil"))]);
    eval(&mut h, "document.getElementById('f').submit()");
    assert_eq!(requests(&h), [format!("{A}/go?")]);
}

#[test]
fn the_path_of_a_source_does_not_count_after_a_redirect() {
    let files = [(&*format!("{A}/go"), ScriptedResponse::redirect(302, "http://b.test/other.svg")), (&*format!("{B}/other.svg"), svg())];
    let policy = "img-src http://a.test/go http://b.test/allowed/";
    assert_eq!(requests(&page(policy, "<img src=/go>", &files)).len(), 2);
    assert_eq!(requests(&page(policy, "<img src=http://b.test/other.svg>", &files)).len(), 0);
}

#[test]
fn a_frame_without_a_response_keeps_the_policy() {
    let attack = "<script>parent.ran = 1; parent.postMessage('ran', '*')</script><img src=http://b.test/leak>";
    let listen = "globalThis.got = null; onmessage = (e) => { got = e.data; }; const f = document.createElement('iframe');";
    let quoted = format!("{attack:?}");
    for make in [
        format!("f.srcdoc = {quoted}; document.body.append(f);"),
        format!("document.body.append(f); f.contentDocument.write({quoted}); f.contentDocument.close();"),
        // A frame does not load such a URL today. If it does one day, the policy must come with it.
        format!("f.src = URL.createObjectURL(new Blob([{quoted}], {{ type: 'text/html' }})); document.body.append(f);"),
        format!("f.src = 'data:text/html,' + encodeURIComponent({quoted}); document.body.append(f);"),
        // A frame in a frame, and a frame that a script of the frame's realm makes.
        format!("f.srcdoc = '<iframe srcdoc=\"' + {quoted}.replaceAll('\"', '&quot;') + '\"></iframe>'; document.body.append(f);"),
        // The new policy of the frame cannot remove the inherited one.
        format!("f.srcdoc = '<meta http-equiv=Content-Security-Policy content=\"script-src *; img-src *\">' + {quoted}; document.body.append(f);"),
        format!("document.body.append(f); const s = f.contentDocument.createElement('script'); s.textContent = 'parent.ran = 1'; f.contentDocument.body.append(s);"),
        "document.body.append(f); try { f.contentWindow.eval('parent.ran = 1'); } catch {}".to_string(),
        "document.body.append(f); try { new f.contentWindow.Function('parent.ran = 1')(); } catch {}".to_string(),
        "document.body.append(f); f.contentWindow.setTimeout('parent.ran = 1', 0);".to_string(),
        "f.src = 'javascript:parent.ran = 1'; document.body.append(f);".to_string(),
        "document.body.append(f); f.contentWindow.location = 'javascript:parent.ran = 1';".to_string(),
        "document.body.append(f); const b = f.contentDocument.createElement('b'); b.setAttribute('onclick', 'top.ran = 1'); f.contentDocument.body.append(b); b.click();".to_string(),
    ] {
        let mut h = page(CLOSED, "", &[]);
        eval(&mut h, &format!("{listen} {make}"));
        assert_eq!(eval(&mut h, "return [globalThis.ran ?? null, got]"), "[null,null]", "{make}");
        assert!(!requests(&h).iter().any(|u| u.contains("b.test")), "{make}: {:?}", requests(&h));
    }
}

#[test]
fn an_inherited_policy_stays_after_a_reload_and_a_move_in_the_history() {
    let mut h = page(CLOSED, "<iframe id=f srcdoc=\"<a id=a href='/next'>x</a><script>parent.ran = 1</script>\"></iframe>", &[(&format!("{A}/next"), doc("next"))]);
    assert_eq!(ran(&mut h), "null");
    eval(&mut h, "document.getElementById('f').contentWindow.location.reload()");
    assert_eq!(ran(&mut h), "null");
    eval(&mut h, "document.getElementById('f').contentDocument.getElementById('a')?.click()");
    eval(&mut h, "history.back()");
    assert_eq!(ran(&mut h), "null");
    // The page changes its own nonce list no more: the copy of the frame does not grow.
    assert!(violations(&mut h).iter().all(|d| d.starts_with("script-src")));
}

#[test]
fn a_document_of_another_origin_has_its_own_policy() {
    let inner = with_policy(doc("<script>globalThis.mine = 1</script><img src=/own.svg>"), "img-src 'self'");
    let mut h = page("script-src 'none'; img-src 'none'; frame-src b.test", "<iframe src=http://b.test/f></iframe>", &[(&format!("{B}/f"), inner), (&format!("{B}/own.svg"), svg())]);
    assert_eq!(eval_frame(&mut h, 0, "return mine"), "1");
    assert!(requests(&h).contains(&format!("{B}/own.svg")));
    // `frame-src` of the page decides about each later URL of the frame, also when the frame navigates itself.
    eval_frame(&mut h, 0, "location.href = 'http://c.test/'");
    assert!(!requests(&h).iter().any(|u| u.contains("c.test")));
    assert_eq!(violations(&mut h), ["frame-src b.test"]);
}

#[test]
fn another_document_is_no_way_around_the_policy() {
    for code in [
        // A script element from a document without a browsing context, and from a template.
        "const d = new DOMParser().parseFromString('<script>globalThis.ran = 1<\\/script>', 'text/html'); document.body.append(document.adoptNode(d.querySelector('script')));",
        "const t = document.createElement('template'); t.innerHTML = '<img src=x onerror=\"globalThis.ran = 1\"><script>globalThis.ran = 1<\\/script>'; document.body.append(t.content);",
        "const d = document.implementation.createHTMLDocument(); const s = d.createElement('script'); s.textContent = 'globalThis.ran = 1'; document.body.append(s);",
        "const d = new DOMParser().parseFromString('<b onclick=\"globalThis.ran = 1\">', 'text/html'); const b = document.importNode(d.querySelector('b'), true); document.body.append(b); b.click();",
        "const d = new DOMParser().parseFromString('<b onclick=\"globalThis.ran = 1\">', 'text/html'); d.querySelector('b').click(); document.body.append(d.querySelector('b')); document.querySelector('b').click();",
        "document.body.insertAdjacentHTML('beforeend', '<svg onload=\"globalThis.ran = 1\"><a href=\"javascript:globalThis.ran = 1\"><text>x</text></a></svg>'); document.querySelector('svg').dispatchEvent(new Event('load'));",
        "document.body.setAttribute('onhashchange', 'globalThis.ran = 1'); location.hash = 'x';",
        "document.body.innerHTML = '<details ontoggle=\"globalThis.ran = 1\" open>x</details>';",
        "setTimeout(eval, 0, 'globalThis.ran = 1');",
        "Promise.resolve('globalThis.ran = 1').then(eval).catch(() => {});",
        "Reflect.construct(Function, ['globalThis.ran = 1'], Object)?.();",
        "(() => {}).constructor('globalThis.ran = 1')();",
        "location.href = 'javascript:globalThis.ran = 1';",
        "open('javascript:globalThis.ran = 1', '_self');",
        "const a = document.createElement('a'); a.href = ' java\\tscript:globalThis.ran = 1'; document.body.append(a); a.click();",
        "const f = document.createElement('form'); f.action = 'javascript:globalThis.ran = 1'; document.body.append(f); f.submit();",
        "document.body.innerHTML = '<meta http-equiv=refresh content=\"0;url=javascript:globalThis.ran = 1\">';",
        "const s = document.createElement('script'); s.src = 'data:text/javascript,globalThis.ran = 1'; document.body.append(s);",
        "const s = document.createElement('script'); s.src = URL.createObjectURL(new Blob(['globalThis.ran = 1'])); document.body.append(s);",
        "const s = document.createElement('script'); s.type = 'importmap'; s.textContent = '{\"imports\":{\"x\":\"data:text/javascript,globalThis.ran = 1\"}}'; document.body.append(s);",
    ] {
        let mut h = page(CLOSED, "", &[]);
        // The call comes from the page, so an error of the attack is not the subject.
        let _ = h.page.eval(&format!("(() => {{ {code} }})()"));
        settle(&mut h);
        assert_eq!(ran(&mut h), "null", "{code}");
        // Without the policy, most attacks run: the test is not empty.
    }
}

#[test]
fn a_style_of_another_document_needs_the_permission_of_this_one() {
    let policy = "style-src 'nonce-n'";
    let color = "return getComputedStyle(document.querySelector('p')).color";
    for code in [
        "const d = document.implementation.createHTMLDocument(); d.body.innerHTML = '<p style=\"color: rgb(1, 2, 3)\">x</p>'; document.body.append(d.querySelector('p'));",
        "document.body.innerHTML = '<p style=\"color: rgb(1, 2, 3)\">x</p>';",
        "document.body.innerHTML = '<p>x</p><style>p { color: rgb(1, 2, 3) }</style>';",
        "const p = document.createElement('p'); p.style.color = 'red'; p.setAttribute('style', 'color: rgb(1, 2, 3)'); document.body.append(p);",
        "const p = document.createElement('p'); p.attributes.setNamedItem(Object.assign(document.createAttribute('style'), { value: 'color: rgb(1, 2, 3)' })); document.body.append(p);",
        "document.body.innerHTML = '<div><template shadowrootmode=open></template></div><p>x</p>'; const r = document.createElement('p'); document.body.prepend(r); const s = r.attachShadow?.call(document.querySelector('div'), { mode: 'open' }); s.innerHTML = '<style>:host { color: rgb(1, 2, 3) }</style><slot></slot>'; document.querySelector('div').append(r);",
    ] {
        let mut h = page(policy, "", &[]);
        eval(&mut h, code);
        assert_eq!(eval(&mut h, color), r#""rgb(0, 0, 0)""#, "{code}");
    }
    // A clone of an element with a style that a script set keeps the style.
    let mut h = page(policy, "", &[]);
    eval(&mut h, "const p = document.createElement('p'); p.style.color = 'rgb(1, 2, 3)'; document.body.append(p.cloneNode(true));");
    assert_eq!(eval(&mut h, color), r#""rgb(1, 2, 3)""#);
}

#[test]
fn a_connection_after_the_document_went_away_has_the_policy_of_the_document() {
    let mut h = page("connect-src 'self'", "<iframe id=f src=/inner></iframe>", &[
        (&format!("{A}/inner"), with_policy(doc(""), "connect-src 'self'")),
        (&format!("{A}/go"), ScriptedResponse::redirect(302, "http://b.test/leak")),
        (&format!("{B}/leak"), doc("")),
    ]);
    h.net.hold("GET", &format!("{A}/go"));
    eval(&mut h, "document.getElementById('f').contentWindow.fetch('/go', { keepalive: true }); document.getElementById('f').remove();");
    h.net.release("GET", &format!("{A}/go"));
    settle(&mut h);
    assert!(requests(&h).contains(&format!("{A}/go")));
    assert!(!requests(&h).contains(&format!("{B}/leak")), "{:?}", requests(&h));
}

#[test]
fn a_broken_policy_permits_nothing_more() {
    for policy in ["script-src 'nonce-'", "script-src 'sha256-x'", "script-src unsafe-inline", "script-src 'unsafe inline'", "script-src javascript", "SCRIPT-SRC 'none' 'nonce-x'", "script-src\u{b}'unsafe-inline'; script-src 'none'"] {
        let mut h = page(policy, "<script nonce=''>globalThis.ran = 1</script>", &[]);
        assert_eq!(ran(&mut h), "null", "{policy:?}");
    }
    // The first directive wins, and a later policy can only take away.
    let mut h = page("script-src 'none'; script-src 'unsafe-inline'", "<script>globalThis.ran = 1</script>", &[]);
    assert_eq!(ran(&mut h), "null");
}

#[test]
fn a_flood_of_violations_has_a_limit() {
    let mut h = page("img-src 'none'", "", &[]);
    eval(&mut h, "globalThis.n = 0; document.addEventListener('securitypolicyviolation', () => { n++; }); for (let i = 0; i < 5000; i++) new Image().src = '/' + i;");
    assert_eq!(eval(&mut h, "return n"), "200");
}

#[test]
fn a_violation_in_a_handler_of_a_violation_does_not_stop_the_page() {
    let mut h = page("img-src 'none'", "", &[]);
    eval(&mut h, "globalThis.n = 0; document.addEventListener('securitypolicyviolation', () => { if (n++ < 20) new Image().src = '/' + n; }); new Image().src = '/x';");
    for _ in 0..10 {
        settle(&mut h);
    }
    assert_eq!(eval(&mut h, "return n"), "21");
}
