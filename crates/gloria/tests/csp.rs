//! `Content-Security-Policy`: one test for each place that starts a request or runs code of a page. The page is at
//! `http://a.test`. `csp_security.rs` has the attack tests.

mod common;
mod policies;

use gloria::host::ScriptedResponse;
use policies::*;

/// A place that starts a request: the directive, the body of the page, and the URL of the request.
const PLACES: &[(&str, &str, &str)] = &[
    ("script-src", "<script src=/r></script>", "/r"),
    ("script-src", "<script type=module src=/r></script>", "/r"),
    ("script-src-elem", "<script src=/r async></script>", "/r"),
    ("style-src", "<link rel=stylesheet href=/r>", "/r"),
    ("style-src-elem", "<link rel=stylesheet href=/r>", "/r"),
    ("img-src", "<img src=/r>", "/r"),
    ("img-src", "<img srcset='/r 1x'>", "/r"),
    ("img-src", "<picture><source srcset=/r><img></picture>", "/r"),
    ("img-src", "<input type=image src=/r>", "/r"),
    ("img-src", "<video poster=/r></video>", "/r"),
    ("img-src", "<svg><image href=/r /></svg>", "/r"),
    ("img-src", "<style>body { background-image: url(/r) }</style>", "/r"),
    ("img-src", "<div style='background-image: url(/r); height: 9px'></div>", "/r"),
    ("img-src", "<style>ul { list-style-image: url(/r) }</style><ul><li>x</ul>", "/r"),
    ("media-src", "<video src=/r></video>", "/r"),
    ("media-src", "<audio src=/r></audio>", "/r"),
    ("media-src", "<video><source src=/r></video>", "/r"),
    ("media-src", "<video><track default src=/r></video>", "/r"),
    ("font-src", "<style>@font-face { font-family: F; src: url(/r) } p { font-family: F }</style><p>text", "/r"),
    ("frame-src", "<iframe src=/r></iframe>", "/r"),
    ("child-src", "<iframe src=/r></iframe>", "/r"),
];

fn response_of(directive: &str) -> ScriptedResponse {
    match directive {
        "img-src" => svg(),
        "media-src" => ScriptedResponse::new(200, "video/gmed", &media_host::gmed("1", 8, 8, 100)),
        "font-src" => ScriptedResponse::new(200, "font/ttf", TTF),
        "frame-src" | "child-src" => doc("inner"),
        d if d.starts_with("style") => css("p { color: red }"),
        _ => js("globalThis.ran = 1"),
    }
}

#[test]
fn a_directive_decides_about_each_request_of_the_document() {
    for (directive, body, path) in PLACES {
        let url = format!("{A}{path}");
        for (policy, sent) in [
            (String::new(), true),
            (format!("{directive} 'self'"), true),
            (format!("{directive} http://a.test/r"), true),
            (format!("{directive} 'none'"), false),
            (format!("{directive} http://b.test"), false),
            (format!("{directive} 'self', {directive} http://b.test"), false),
            // The inline styles of the test are not the subject.
            ("default-src 'none'; style-src-elem 'unsafe-inline'; style-src-attr 'unsafe-inline'".to_string(), false),
            (format!("default-src 'none'; {directive} 'self' 'unsafe-inline'; style-src 'unsafe-inline'"), true),
        ] {
            let mut h = page(&policy, body, &[(&url, response_of(directive))]);
            assert_eq!(requests(&h).contains(&url), sent, "{policy} / {body}");
            assert_eq!(violations(&mut h).is_empty(), sent, "{policy} / {body}");
        }
    }
}

#[test]
fn the_imports_of_a_style_sheet_and_of_a_module_need_permission() {
    let files = [(&*format!("{A}/a.css"), css("@import url(http://b.test/b.css);")), (&*format!("{B}/b.css"), css("p { color: red }"))];
    for (policy, sent) in [("style-src 'self'", false), ("style-src 'self' b.test", true)] {
        let h = page(policy, "<link rel=stylesheet href=/a.css>", &files);
        assert_eq!(requests(&h).contains(&format!("{B}/b.css")), sent, "{policy}");
    }
    let module = js("import 'http://b.test/b.js'; globalThis.ran = 'a'");
    let open = js("globalThis.ran = 'b'").header("Access-Control-Allow-Origin", "*");
    let files = [(&*format!("{A}/a.js"), module), (&*format!("{B}/b.js"), open)];
    for (policy, ran) in [("script-src 'self'", "null"), ("script-src 'self' b.test", r#""a""#)] {
        let mut h = page(policy, "<script type=module src=/a.js></script>", &files);
        assert_eq!(eval(&mut h, "return globalThis.ran ?? null"), ran, "{policy}");
    }
    // `import()`, also with a `data:` URL.
    let code = |url: &str| format!("<script nonce=n>globalThis.out = []; import('{url}').then(() => out.push('loaded'), (e) => out.push(e.name));</script>");
    for (policy, url, out) in [
        ("script-src 'nonce-n'", "/b.js", r#"["loaded"]"#),
        ("script-src 'nonce-n'", "data:text/javascript,1", r#"["loaded"]"#),
        ("script-src-elem 'nonce-n'; script-src data:", "/b.js", r#"["loaded"]"#),
    ] {
        let mut h = page(policy, &code(url), &[(&format!("{A}/b.js"), js("1"))]);
        assert_eq!(eval(&mut h, "return out"), out, "{policy} {url}: the modules of a script have its nonce");
    }
    for (policy, url, out) in [
        ("script-src 'unsafe-inline'", "/b.js", r#"["TypeError"]"#),
        ("script-src 'unsafe-inline'", "data:text/javascript,1", r#"["TypeError"]"#),
        ("script-src 'unsafe-inline' data:", "data:text/javascript,1", r#"["loaded"]"#),
        ("script-src 'unsafe-inline' 'self'", "/b.js", r#"["loaded"]"#),
    ] {
        let mut h = page(policy, &code(url), &[(&format!("{A}/b.js"), js("1"))]);
        assert_eq!(eval(&mut h, "return out"), out, "{policy} {url}");
    }
}

#[test]
fn a_data_url_needs_its_scheme() {
    let image = format!("<img id=i src=\"data:image/svg+xml,{}\">", SVG.replace('#', "%23"));
    for (policy, width) in [("", "10"), ("img-src 'self'", "0"), ("img-src *", "0"), ("img-src data:", "10")] {
        let mut h = page(policy, &image, &[]);
        assert_eq!(eval(&mut h, "return document.getElementById('i').naturalWidth"), width, "{policy}");
    }
    for (policy, ran) in [("script-src 'self'", "null"), ("script-src data:", "1")] {
        let mut h = page(policy, "<script src='data:text/javascript,globalThis.ran = 1'></script>", &[]);
        assert_eq!(eval(&mut h, "return globalThis.ran ?? null"), ran, "{policy}");
    }
    for (policy, color) in [("style-src 'self'", r#""rgb(0, 0, 0)""#), ("style-src data:", r#""rgb(1, 2, 3)""#)] {
        let mut h = page(policy, "<link rel=stylesheet href='data:text/css,body{color:rgb(1,2,3)}'>", &[]);
        assert_eq!(eval(&mut h, "return getComputedStyle(document.body).color"), color, "{policy}");
    }
}

#[test]
fn inline_scripts() {
    // The digest is the one of the text `globalThis.ran = 1`.
    let hash = {
        let mut h = page("", "", &[]);
        eval(&mut h, "crypto.subtle.digest('SHA-256', new TextEncoder().encode('globalThis.ran = 1')).then((d) => { globalThis.d = btoa(String.fromCharCode(...new Uint8Array(d))); });");
        h.page.eval("d").unwrap()
    };
    for (policy, ran) in [
        (String::new(), true),
        ("script-src 'self'".to_string(), false),
        ("default-src 'self'".to_string(), false),
        ("img-src 'self'".to_string(), true),
        ("script-src 'unsafe-inline'".to_string(), true),
        ("script-src 'nonce-n'".to_string(), true),
        ("script-src 'nonce-N'".to_string(), false),
        // A nonce or a hash makes 'unsafe-inline' empty.
        ("script-src 'unsafe-inline' 'nonce-x'".to_string(), false),
        (format!("script-src 'sha256-{hash}'"), true),
        ("script-src 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='".to_string(), false),
        ("script-src-elem 'none'; script-src 'unsafe-inline'".to_string(), false),
        ("script-src-attr 'none'; script-src 'unsafe-inline'".to_string(), true),
    ] {
        for kind in ["", "type=module"] {
            let mut h = page(&policy, &format!("<script nonce=n {kind}>globalThis.ran = 1</script>"), &[]);
            assert_eq!(eval(&mut h, "return globalThis.ran ?? null"), if ran { "1" } else { "null" }, "{policy} {kind}");
            assert_eq!(violations(&mut h).is_empty(), ran, "{policy}");
        }
    }
    // A script that a script makes has the same rules.
    let mut h = page("script-src 'self'", "", &[]);
    eval(&mut h, "const s = document.createElement('script'); s.textContent = 'globalThis.ran = 1'; document.body.append(s);");
    assert_eq!(eval(&mut h, "return globalThis.ran ?? null"), "null");
}

#[test]
fn event_handler_attributes_and_javascript_urls() {
    for (policy, ran) in [
        ("", true),
        ("script-src 'self'", false),
        ("script-src 'nonce-n'", false),
        ("script-src 'unsafe-inline'", true),
        ("script-src-attr 'none'; script-src 'unsafe-inline'", false),
        ("script-src-attr 'unsafe-inline'; script-src 'self'", true),
    ] {
        let mut h = page(policy, "<button id=b onclick='globalThis.ran = 1'>b</button>", &[]);
        assert_eq!(eval(&mut h, "document.getElementById('b').click(); return globalThis.ran ?? null"), if ran { "1" } else { "null" }, "{policy}");
        // A function of a script is not inline code.
        assert_eq!(eval(&mut h, "const b = document.getElementById('b'); b.onclick = () => { globalThis.ran = 2; }; b.click(); return ran"), "2", "{policy}");
    }
    // `'unsafe-hashes'` permits a handler with a digest.
    let mut h = page("", "", &[]);
    eval(&mut h, "crypto.subtle.digest('SHA-256', new TextEncoder().encode('globalThis.ran = 1')).then((d) => { globalThis.d = btoa(String.fromCharCode(...new Uint8Array(d))); });");
    let hash = h.page.eval("d").unwrap();
    for (policy, ran) in [(format!("script-src 'sha256-{hash}'"), "null"), (format!("script-src 'unsafe-hashes' 'sha256-{hash}'"), "1")] {
        let mut h = page(&policy, "<button id=b onclick='globalThis.ran = 1'>b</button>", &[]);
        assert_eq!(eval(&mut h, "document.getElementById('b').click(); return globalThis.ran ?? null"), ran, "{policy}");
    }
    for (policy, ran) in [("script-src 'self'", "null"), ("script-src 'unsafe-inline'", "1"), ("script-src-elem 'self'; script-src 'unsafe-inline'", "null")] {
        let mut h = page(policy, "<a id=a href='javascript:globalThis.ran = 1; undefined'>a</a>", &[]);
        eval(&mut h, "document.getElementById('a').click()");
        assert_eq!(eval(&mut h, "return globalThis.ran ?? null"), ran, "{policy}");
    }
}

#[test]
fn inline_styles() {
    let color = "return getComputedStyle(document.getElementById('p')).color";
    for (policy, body, used) in [
        ("", "<style>p { color: rgb(1, 2, 3) }</style><p id=p>", true),
        ("style-src 'self'", "<style>p { color: rgb(1, 2, 3) }</style><p id=p>", false),
        ("style-src 'unsafe-inline'", "<style>p { color: rgb(1, 2, 3) }</style><p id=p>", true),
        ("style-src 'nonce-n'", "<style nonce=n>p { color: rgb(1, 2, 3) }</style><p id=p>", true),
        ("style-src 'nonce-n'", "<style nonce=m>p { color: rgb(1, 2, 3) }</style><p id=p>", false),
        ("style-src-attr 'none'", "<style>p { color: rgb(1, 2, 3) }</style><p id=p>", true),
        ("style-src 'self'", "<p id=p style='color: rgb(1, 2, 3)'>", false),
        ("style-src 'nonce-n'", "<p id=p nonce=n style='color: rgb(1, 2, 3)'>", false),
        ("style-src 'unsafe-inline'", "<p id=p style='color: rgb(1, 2, 3)'>", true),
        ("style-src-elem 'none'", "<p id=p style='color: rgb(1, 2, 3)'>", true),
        ("default-src 'self'", "<p id=p style='color: rgb(1, 2, 3)'>", false),
    ] {
        let mut h = page(policy, body, &[]);
        assert_eq!(eval(&mut h, color), if used { r#""rgb(1, 2, 3)""# } else { r#""rgb(0, 0, 0)""# }, "{policy} {body}");
        assert_eq!(violations(&mut h).is_empty(), used, "{policy} {body}");
    }
}

#[test]
fn a_script_can_change_a_style_with_the_cssom_and_not_with_the_attribute() {
    let mut h = page("style-src 'self'", "<p id=p style='color: rgb(9, 9, 9)'>", &[]);
    let color = "return getComputedStyle(document.getElementById('p')).color";
    eval(&mut h, "document.getElementById('p').style.color = 'rgb(1, 2, 3)';");
    assert_eq!(eval(&mut h, color), r#""rgb(1, 2, 3)""#);
    eval(&mut h, "document.getElementById('p').style.cssText = 'color: rgb(4, 5, 6)';");
    assert_eq!(eval(&mut h, color), r#""rgb(4, 5, 6)""#);
    eval(&mut h, "document.getElementById('p').setAttribute('style', 'color: rgb(7, 7, 7)');");
    assert_eq!(eval(&mut h, color), r#""rgb(0, 0, 0)""#);
    // The declarations of an attribute that has no effect do not come back with a change of another property.
    assert_eq!(eval(&mut h, "return document.getElementById('p').style.length"), "0");
    eval(&mut h, "const s = new CSSStyleSheet(); s.replaceSync('p { color: rgb(8, 8, 8) }'); document.adoptedStyleSheets = [s];");
    assert_eq!(eval(&mut h, color), r#""rgb(8, 8, 8)""#);
}

#[test]
fn a_string_becomes_code_only_with_unsafe_eval() {
    let attempts = "const t = (f) => { try { return f(); } catch (e) { return e.name; } };
        return [t(() => eval('1 + 1')), t(() => (0, eval)('1 + 1')), t(() => new Function('return 2')()), t(() => Function('a', 'return a')(2)),
          t(() => Object.getPrototypeOf(async () => {}).constructor('return 2') && 2), t(() => eval(5))]";
    let code = |inner: &str| format!("<script nonce=n>globalThis.out = (() => {{ {inner} }})(); setTimeout('globalThis.timer = 1', 0); setInterval('globalThis.interval = 1', 5);</script>");
    for (policy, out, timer) in [
        ("", "[2,2,2,2,2,5]", "[1,1]"),
        ("script-src 'nonce-n'", r#"["EvalError","EvalError","EvalError","EvalError","EvalError",5]"#, "[null,null]"),
        ("default-src 'nonce-n'", r#"["EvalError","EvalError","EvalError","EvalError","EvalError",5]"#, "[null,null]"),
        ("script-src 'nonce-n' 'unsafe-eval'", "[2,2,2,2,2,5]", "[1,1]"),
        ("script-src 'nonce-n' 'wasm-unsafe-eval'", r#"["EvalError","EvalError","EvalError","EvalError","EvalError",5]"#, "[null,null]"),
        // `script-src-elem` is not for `eval`.
        ("script-src-elem 'nonce-n'", "[2,2,2,2,2,5]", "[1,1]"),
    ] {
        let mut h = page(policy, &code(attempts), &[]);
        assert_eq!(eval(&mut h, "return out"), out, "{policy}");
        assert_eq!(eval(&mut h, "return [globalThis.timer ?? null, globalThis.interval ?? null]"), timer, "{policy}");
    }
}

#[test]
fn the_requests_of_scripts() {
    let calls: &[(&str, &str)] = &[
        ("fetch", "fetch('/r').then((r) => out.push(r.status), (e) => out.push(e.name))"),
        ("XMLHttpRequest", "const x = new XMLHttpRequest(); x.open('GET', '/r'); x.onload = () => out.push(x.status); x.onerror = () => out.push('TypeError'); x.send()"),
        ("synchronous XMLHttpRequest", "const x = new XMLHttpRequest(); x.open('GET', '/r', false); try { x.send(); out.push(x.status); } catch (e) { out.push('TypeError'); }"),
    ];
    for (name, call) in calls {
        for (policy, ok) in [("", true), ("connect-src 'self'", true), ("connect-src 'none'", false), ("default-src b.test", false)] {
            let mut h = page(policy, "", &[(&format!("{A}/r"), doc(""))]);
            eval(&mut h, &format!("globalThis.out = []; {call}"));
            assert_eq!(eval(&mut h, "return out"), if ok { "[200]" } else { r#"["TypeError"]"# }, "{name} {policy}");
            assert_eq!(requests(&h).len(), ok as usize, "{name} {policy}");
            assert_eq!(violations(&mut h).len(), !ok as usize, "{name} {policy}: one violation gives one line");
        }
    }
    // An `EventSource` that the page refused does not connect again.
    let mut h = page("connect-src 'none'", "", &[]);
    eval(&mut h, "globalThis.s = new EventSource('/r')");
    h.clock.advance(60_000.0);
    settle(&mut h);
    assert_eq!((requests(&h).len(), eval(&mut h, "return s.readyState").as_str()), (0, "2"));
    let mut h = page("connect-src 'none'", "", &[]);
    eval(&mut h, "navigator.sendBeacon('/r', 'x')");
    assert_eq!(requests(&h), Vec::<String>::new());
    assert_eq!(violations(&mut h), ["connect-src 'none'"]);
}

#[test]
fn workers() {
    let script = js("postMessage('started')");
    let start = "globalThis.out = []; const w = new Worker('/w.js'); w.onmessage = (e) => out.push(e.data); w.onerror = () => out.push('error');";
    for (policy, ok) in [
        ("", true),
        ("worker-src 'self'", true),
        ("worker-src 'none'", false),
        ("child-src 'none'", false),
        ("script-src 'none'", false),
        ("default-src 'none'", false),
        ("script-src 'none'; worker-src 'self'", true),
    ] {
        let mut h = page(policy, "", &[(&format!("{A}/w.js"), script.clone())]);
        eval(&mut h, start);
        assert_eq!(eval(&mut h, "return out"), if ok { r#"["started"]"# } else { r#"["error"]"# }, "{policy}");
        assert_eq!(requests(&h).len(), ok as usize, "{policy}");
    }
}

/// Runs `code` as the script of a worker whose response has `policy`. The result is the list of its messages.
fn in_worker(owner: &str, policy: &str, code: &str, files: &[(&str, ScriptedResponse)]) -> String {
    let mut all = files.to_vec();
    let url = format!("{A}/w.js");
    all.push((&url, with_policy(js(code), policy)));
    let mut h = page(owner, "", &all);
    eval(&mut h, "globalThis.out = []; const w = new Worker('/w.js'); w.onmessage = (e) => out.push(e.data); w.onerror = (e) => { out.push(e.message); e.preventDefault(); };");
    eval(&mut h, "return out")
}

#[test]
fn a_worker_has_the_policy_of_its_response() {
    let connect = "fetch('/r').then((r) => postMessage(r.status), (e) => postMessage(e.name))";
    let files = [(&*format!("{A}/r"), doc("")), (&*format!("{A}/lib.js"), js("self.lib = 1"))];
    assert_eq!(in_worker("", "connect-src 'none'", connect, &files), r#"["TypeError"]"#);
    // The policy of the document is not the policy of a worker with a response.
    assert_eq!(in_worker("connect-src 'none'", "", connect, &files), "[200]");
    let import = "try { importScripts('/lib.js'); postMessage(lib); } catch (e) { postMessage(e.name); }";
    assert_eq!(in_worker("", "script-src 'none'", import, &files), r#"["NetworkError"]"#);
    assert_eq!(in_worker("", "script-src 'self'", import, &files), "[1]");
    let string = "try { postMessage(eval('1')); } catch (e) { postMessage(e.name); }";
    assert_eq!(in_worker("", "script-src 'self'", string, &files), r#"["EvalError"]"#);
    assert_eq!(in_worker("script-src 'self'", "", string, &files), "[1]");
    let module = "import('/lib.js').then(() => postMessage('loaded'), (e) => postMessage(e.name))";
    assert_eq!(in_worker("", "script-src 'none'", module, &files), r#"["TypeError"]"#);
    let event = "addEventListener('securitypolicyviolation', (e) => postMessage([e.effectiveDirective, e.blockedURI, e.documentURI, e.target === self])); fetch('/r').catch(() => {})";
    assert_eq!(in_worker("", "connect-src 'none'", event, &files), r#"[["connect-src","http://a.test/r","http://a.test/w.js",true]]"#);
}

#[test]
fn a_worker_without_a_response_has_the_policy_of_its_owner() {
    let connect = "fetch('http://a.test/r').then((r) => postMessage(r.status), (e) => postMessage(e.name))";
    for url in ["'data:text/javascript,' + encodeURIComponent(code)", "URL.createObjectURL(new Blob([code]))"] {
        let mut h = page("connect-src 'none'; worker-src data: blob:", "", &[(&format!("{A}/r"), doc("").header("Access-Control-Allow-Origin", "*"))]);
        eval(&mut h, &format!("globalThis.out = []; const code = {}; const w = new Worker({url}); w.onmessage = (e) => out.push(e.data);", format_args!("\"{connect}\"")));
        assert_eq!(eval(&mut h, "return out"), r#"["TypeError"]"#, "{url}");
        let mut h = page("worker-src 'self'", "", &[]);
        eval(&mut h, &format!("globalThis.out = []; const code = 'postMessage(1)'; const w = new Worker({url}); w.onmessage = (e) => out.push(e.data); w.onerror = () => out.push('error');"));
        assert_eq!(eval(&mut h, "return out"), r#"["error"]"#, "{url}");
    }
}

#[test]
fn forms_and_the_base_url() {
    for (policy, sent) in [("", true), ("form-action 'self'", true), ("form-action 'none'", false), ("default-src 'none'", true), ("form-action b.test", false)] {
        let mut h = page(policy, "<form id=f action=/r><input name=a value=1></form>", &[(&format!("{A}/r?a=1"), doc("<p>done"))]);
        eval(&mut h, "document.getElementById('f').submit()");
        assert_eq!(requests(&h).contains(&format!("{A}/r?a=1")), sent, "{policy}");
        assert_eq!(violations(&mut h).is_empty(), sent, "{policy}");
        assert_eq!(eval(&mut h, "return document.body.textContent.includes('done')"), sent.to_string(), "{policy}");
    }
    for (policy, base) in [("", "http://b.test/x"), ("base-uri 'self'", "http://a.test/x"), ("base-uri 'none'", "http://a.test/x"), ("base-uri b.test", "http://b.test/x"), ("default-src 'none'", "http://b.test/x")] {
        let mut h = page(policy, "<base href='http://b.test/'><a id=a href=x>a</a>", &[]);
        assert_eq!(eval(&mut h, "return document.getElementById('a').href"), format!("\"{base}\""), "{policy}");
    }
}

#[test]
fn the_directive_sandbox() {
    // The frame with the directive has an opaque origin, and its scripts do not run without `allow-scripts`.
    for (policy, seen) in [("sandbox", "null"), ("sandbox allow-scripts", r#""null""#), ("sandbox allow-scripts allow-same-origin", r#""http://a.test""#)] {
        let inner = with_policy(doc("<script>parent.postMessage(origin, '*')</script>"), policy);
        let mut h = page("", "<script>globalThis.got = null; onmessage = (e) => { got = e.data; }</script><iframe src=/inner></iframe>", &[(&format!("{A}/inner"), inner)]);
        assert_eq!(eval(&mut h, "return got"), seen, "{policy}");
    }
    let mut h = page("sandbox allow-scripts", "<script>globalThis.mine = origin</script>", &[]);
    assert_eq!(eval(&mut h, "return mine"), r#""null""#);
}

#[test]
fn the_event_and_the_console() {
    let mut h = page("img-src 'none'; script-src 'self' 'report-sample'", "<p id=p></p>", &[]);
    eval(&mut h, WATCH);
    eval(&mut h, "document.addEventListener('securitypolicyviolation', (e) => { globalThis.last = e; }, { once: true }); const i = new Image(); i.src = 'http://u:p@b.test/x?y#z';");
    assert_eq!(eval(&mut h, "return seen"), r#"[["img-src","http://b.test/x?y","enforce","document"]]"#);
    assert_eq!(
        eval(&mut h, "return [last instanceof SecurityPolicyViolationEvent, last.isTrusted, last.bubbles, last.composed, last.documentURI, last.referrer, last.violatedDirective, last.originalPolicy, last.statusCode, last.sample]"),
        r#"[true,true,true,true,"http://a.test/","","img-src","img-src 'none'; script-src 'self' 'report-sample'",200,""]"#
    );
    // The event of inline code goes to its element.
    eval(&mut h, "seen.length = 0; const s = document.createElement('script'); s.textContent = 'globalThis.ran = 1; // a comment that is longer than the sample'; document.body.append(s); document.addEventListener('securitypolicyviolation', (e) => { globalThis.last = e; }, { once: true });");
    assert_eq!(eval(&mut h, "return [seen, last.sample]"), r#"[[["script-src-elem","inline","enforce","script"]],"globalThis.ran = 1; // a comment that is"]"#);
    let log = console(&mut h);
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log[0].contains("img-src 'none'") && log[0].contains("b.test/x"), "{log:?}");
}

#[test]
fn a_report_only_policy_changes_nothing() {
    let response = doc("<script>globalThis.ran = eval('1')</script><style>p { color: rgb(1, 2, 3) }</style><p id=p onclick='globalThis.clicked = 1'>x</p>")
        .header("Content-Security-Policy-Report-Only", "default-src 'none'; base-uri 'none'; form-action 'none'; sandbox; report-uri /report");
    let mut h = open(&format!("{A}/"), response, &[(&format!("{A}/i.svg"), svg())]);
    assert_eq!(eval(&mut h, "document.getElementById('p').click(); return [ran, clicked, getComputedStyle(document.getElementById('p')).color]"), r#"[1,1,"rgb(1, 2, 3)"]"#);
    eval(&mut h, WATCH);
    eval(&mut h, "globalThis.i = new Image(); i.src = '/i.svg';");
    assert_eq!(eval(&mut h, "return [i.naturalWidth, seen]"), r#"[10,[["img-src","http://a.test/i.svg","report","document"]]]"#);
    assert_eq!(requests(&h), [format!("{A}/i.svg")], "the page sends no report");
    let log = console(&mut h);
    assert!(log.iter().filter(|l| l.contains("[report only]")).count() >= 4, "{log:?}");
}

#[test]
fn a_policy_in_a_meta_element() {
    let meta = |policy: &str| format!("<meta http-equiv=content-security-policy content=\"{policy}\">");
    let head = |policy: &str, more: &str| ScriptedResponse::html(&format!("<!doctype html><head><script>globalThis.before = 1</script>{}{more}</head><body><script>globalThis.after = 1</script><img src=/i.svg></body>", meta(policy)));
    let url = format!("{A}/");
    let mut h = open(&url, head("script-src 'self'; img-src 'none'", ""), &[]);
    assert_eq!(eval(&mut h, "return [before, globalThis.after ?? null]"), "[1,null]");
    assert_eq!(requests(&h), Vec::<String>::new());
    // The directives that a `meta` element cannot have, and a `meta` element in the body.
    let mut h = open(&url, head("sandbox; frame-ancestors 'none'; report-uri /x", ""), &[(&format!("{A}/i.svg"), svg())]);
    assert_eq!(eval(&mut h, "return [before, after, origin]"), r#"[1,1,"http://a.test"]"#);
    assert_eq!(console(&mut h).iter().filter(|l| l.contains("in a 'meta' element")).count(), 3);
    let mut h = page("", &format!("{}<script>globalThis.after = 1</script>", meta("script-src 'none'")), &[]);
    assert_eq!(eval(&mut h, "return after"), "1");
    // A script can add a policy. The page has both.
    let mut h = page("img-src 'self'", "", &[]);
    eval(&mut h, "const m = document.createElement('meta'); m.httpEquiv = 'Content-Security-Policy'; m.content = \"connect-src 'none'\"; document.head.append(m); fetch('/x').catch(() => {}); new Image().src = 'http://b.test/i';");
    assert_eq!(requests(&h), Vec::<String>::new());
    assert_eq!(violations(&mut h), ["connect-src 'none'", "img-src 'self'"]);
}

#[test]
fn strict_dynamic() {
    let files = [(&*format!("{A}/a.js"), js("const s = document.createElement('script'); s.src = 'http://b.test/b.js'; document.head.append(s); globalThis.a = 1")), (&*format!("{B}/b.js"), js("globalThis.b = 1"))];
    let policy = "script-src 'nonce-n' 'strict-dynamic' 'self' 'unsafe-inline'";
    let mut h = page(policy, "<script nonce=n src=/a.js></script>", &files);
    assert_eq!(eval(&mut h, "return [globalThis.a ?? null, globalThis.b ?? null]"), "[1,1]", "a script that a permitted script makes can load");
    // `'self'` has no effect, and a script that the parser made needs a nonce.
    let mut h = page(policy, "<script src=/a.js></script>", &files);
    assert_eq!(eval(&mut h, "return globalThis.a ?? null"), "null");
    let mut h = page(policy, "<script nonce=n>document.write('<script src=/a.js><\\/script>')</script>", &files);
    assert_eq!(eval(&mut h, "return globalThis.a ?? null"), "null");
}

#[test]
fn a_hash_of_the_integrity_metadata_permits_a_script() {
    // The digests of net_integrity.rs.
    let script = "globalThis.ran = (globalThis.ran || 0) + 1;";
    let digest = "sha256-6ak83Kches850XtWueYdQLLKZuripAfJd/UFB1jNJGE=";
    for (integrity, ran) in [(format!("integrity='{digest}'"), "1"), (String::new(), "null")] {
        let mut h = page(&format!("script-src '{digest}'"), &format!("<script src=/a.js {integrity}></script>"), &[(&format!("{A}/a.js"), js(script))]);
        assert_eq!(eval(&mut h, "return globalThis.ran ?? null"), ran);
    }
}

#[test]
fn upgrade_insecure_requests() {
    let files = [("https://a.test/i.svg", svg()), ("https://a.test/r", doc("")), ("https://a.test/f", doc("inner")), ("https://a.test/a.js", js("globalThis.ran = 1"))];
    let mut h = page("upgrade-insecure-requests", "<img src=/i.svg><script src=/a.js></script><iframe src=/f></iframe>", &files);
    eval(&mut h, "fetch('/r')");
    let mut sent = requests(&h);
    sent.sort();
    assert_eq!(sent, ["https://a.test/a.js", "https://a.test/f", "https://a.test/i.svg", "https://a.test/r"]);
}

#[test]
fn a_document_that_the_page_makes_around_a_response() {
    // A server of images sends such a policy with each file. The page shows the image and the text.
    let policy = "default-src 'none'; style-src 'unsafe-inline'; sandbox";
    let mut h = open(&format!("{A}/i.svg"), with_policy(svg(), policy), &[]);
    assert_eq!(eval(&mut h, "return [document.images[0].naturalWidth, origin]"), r#"[10,"null"]"#);
    assert_eq!(console(&mut h), Vec::<String>::new());
    let mut h = open(&format!("{A}/t"), with_policy(ScriptedResponse::new(200, "text/plain", b"<b>text"), "default-src 'none'"), &[]);
    assert_eq!(eval(&mut h, "return [document.body.textContent, getComputedStyle(document.querySelector('pre')).whiteSpace]"), r#"["<b>text","pre-wrap"]"#);
}

#[test]
fn what_a_policy_does_not_say_stays_as_it_was() {
    let mut h = page("no-such-directive x; img-src 'no-such-source' 'self'; require-trusted-types-for 'no-such-group'", "<script>globalThis.ran = 1</script><img src=/i.svg>", &[(&format!("{A}/i.svg"), svg())]);
    assert_eq!(eval(&mut h, "return ran"), "1");
    assert_eq!(requests(&h), [format!("{A}/i.svg")]);
    let log = console(&mut h);
    assert_eq!(log.len(), 3, "{log:?}");
}
