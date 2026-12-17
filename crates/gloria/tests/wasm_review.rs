//! The attack tests of an independent review of WebAssembly in a page (docs/browser-design.md, section 9,
//! "WebAssembly"). Each test is a way to compile code that a policy forbids, to give a module to another agent
//! cluster, or to stop the page. It must fail.

mod common;
mod policies;

use policies::*;

const TOOLS: &str = "var add = new Uint8Array([0,97,115,109,1,0,0,0,1,7,1,96,2,127,127,1,127,3,2,1,0,7,7,1,3,97,100,100,0,0,10,9,1,7,0,32,0,32,1,106,11]);
    var attempt = (f) => { try { return String(f()); } catch (e) { return e.name + ': ' + e.message; } }; 0";

fn start(policy: &str, body: &str, files: &[(&str, gloria::host::ScriptedResponse)]) -> Harness {
    let mut h = page(policy, body, files);
    h.page.eval(TOOLS).unwrap();
    h
}

/// A ShadowRealm has `WebAssembly`. Its streaming functions use the hook of the page, which refuses a value that is
/// not a `Response` of the page. A script reaches a ShadowRealm only with a string as code, so a policy that forbids
/// WebAssembly forbids the realm too.
#[test]
fn attack_a_shadow_realm_uses_the_hooks_of_the_page() {
    let mut h = start("", "", &[]);
    let code = "globalThis.out = 'waits'; const r = new ShadowRealm();
        r.evaluate(`(done) => { const m = new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]));
            Promise.all([1, { status: 200 }, m].map((s) => WebAssembly.compileStreaming(s).then(() => 'module', (e) => e.name))).then((v) => done(String(v))); }`)((v) => { out = v; })";
    eval(&mut h, code);
    settle(&mut h);
    assert_eq!(eval(&mut h, "return out"), r#""TypeError,TypeError,TypeError""#);
    let mut h = start("script-src 'self' 'unsafe-inline'", "", &[]);
    assert!(eval(&mut h, "return attempt(() => new ShadowRealm().evaluate('WebAssembly'))").starts_with("\"EvalError: "));
}

/// A frame with the `sandbox` attribute has an opaque origin: it is in another agent cluster, and a module does not go there.
#[test]
fn attack_a_module_does_not_go_to_a_sandboxed_frame() {
    let frame = "<script>onmessage = (e) => parent.postMessage('message ' + typeof e.data.m, '*'); onmessageerror = (e) => parent.postMessage('error', '*');</script>";
    let mut h = start("", "<iframe id=f sandbox='allow-scripts' src='/f'></iframe>", &[("http://a.test/f", doc(frame))]);
    eval(&mut h, "globalThis.m = new WebAssembly.Module(add); globalThis.got = []; onmessage = (e) => { got.push(e.data); }; document.getElementById('f').contentWindow.postMessage({ m }, '*');");
    settle(&mut h);
    assert_eq!(eval(&mut h, "return got"), r#"["error"]"#);
}


/// A message waits while its frame navigates to another origin. The new document must not get the module.
#[test]
fn attack_a_frame_navigates_before_the_message_comes() {
    let other = "<script>onmessage = (e) => parent.postMessage('b got ' + typeof e.data, '*'); onmessageerror = () => parent.postMessage('b error', '*'); parent.postMessage('b ready', '*');</script>";
    let same = "<script>onmessage = (e) => parent.postMessage('a got ' + typeof e.data, '*');</script>";
    let mut h = start("", "<iframe id=f src='/f'></iframe>", &[("http://a.test/f", doc(same)), ("http://b.test/g", doc(other))]);
    eval(&mut h, "globalThis.m = new WebAssembly.Module(add); globalThis.got = []; onmessage = (e) => { got.push(e.data); };
        const f = document.getElementById('f'); f.contentWindow.postMessage(m, '*'); f.contentWindow.postMessage(m, 'http://a.test'); f.src = 'http://b.test/g';");
    settle(&mut h);
    let got = eval(&mut h, "return got");
    assert!(!got.contains("b got") && got.contains("b ready"), "{got}");
}
