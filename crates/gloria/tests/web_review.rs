//! The tests of an independent review of the web interfaces: the Navigation API, Trusted Types, the metrics of a document,
//! the Cookie Store API, and their place in the session history.

mod common;
mod policies;
use gloria::host::ScriptedResponse;
use policies::*;

/// `log` gets the result of each promise that `note` names.
const NAV: &str = "<script>var log = []; const note = (n, r) => { for (const k of ['committed', 'finished']) r[k].then(() => log.push(n + ' ' + k), (e) => log.push(n + ' ' + k + ' ' + e.name)); };</script>";
/// What the Navigation API gives to a document.
const SHOW: &str = "<script>var key = navigation.currentEntry?.key, state = navigation.currentEntry?.getState() ?? null;</script>";

fn site(files: &[(&str, ScriptedResponse)]) -> Harness {
    open(&format!("{A}/1"), doc(&format!("{NAV}<a id=part href=#part>AAAA</a>")), files)
}

fn no_content() -> ScriptedResponse {
    ScriptedResponse::new(204, "text/plain", b"")
}

#[test]
fn a_precommit_handler_does_not_hold_the_user() {
    // One action of the user permits a page to stop one traversal. A handler that rejects or never ends stops it too.
    for handler in ["() => Promise.reject(1)", "() => new Promise(() => {})"] {
        let mut h = site(&[]);
        eval(&mut h, "history.pushState(1, '', '#a'); history.pushState(1, '', '#b')");
        eval(&mut h, &format!("navigation.onnavigate = (e) => {{ if (e.navigationType === 'traverse' && e.cancelable) e.intercept({{ precommitHandler: {handler} }}); }}"));
        h.click_id("part");
        let mut places = Vec::new();
        for _ in 0..3 {
            h.page.go_back();
            settle(&mut h);
            places.push(h.page.history().1);
        }
        assert_eq!(places, [3, 2, 1], "{handler}");
    }
}

#[test]
fn the_state_of_a_navigation_does_not_go_to_another_origin() {
    for code in ["navigation.navigate('http://b.test/', { state: 'mine' })", "navigation.navigate('/r', { state: 'mine' })", "navigation.navigate('http://b.test/', { state: 'mine', history: 'replace' })"] {
        let mut h = site(&[("http://b.test/", doc(SHOW)), (&format!("{A}/r"), ScriptedResponse::redirect(302, "http://b.test/"))]);
        eval(&mut h, code);
        assert_eq!(eval(&mut h, "return [location.href, state]"), r#"["http://b.test/",null]"#, "{code}");
    }
    // The same origin gets it.
    let mut h = site(&[(&format!("{A}/2"), doc(SHOW))]);
    eval(&mut h, "navigation.navigate('/2', { state: 'mine' })");
    assert_eq!(eval(&mut h, "return [location.href, state]"), r#"["http://a.test/2","mine"]"#);
}

#[test]
fn the_key_of_an_entry_does_not_go_to_another_origin() {
    for code in ["navigation.navigate('http://b.test/', { history: 'replace' })", "location.replace('http://b.test/')"] {
        let mut h = site(&[("http://b.test/", doc(SHOW))]);
        let key = eval(&mut h, "return navigation.currentEntry.key");
        eval(&mut h, code);
        assert_eq!(eval(&mut h, "return location.href"), r#""http://b.test/""#);
        assert_ne!(eval(&mut h, "return key"), key, "{code}");
    }
    let mut h = site(&[(&format!("{A}/2"), doc(SHOW))]);
    let key = eval(&mut h, "return navigation.currentEntry.key");
    eval(&mut h, "location.replace('/2')");
    assert_eq!(eval(&mut h, "return key"), key, "a replacement in one origin keeps the key");
}

#[test]
fn the_state_of_a_navigation_without_a_document_goes_away() {
    let mut h = open(&format!("{A}/"), doc("<iframe src=/f></iframe>"), &[(&format!("{A}/f"), doc("")), (&format!("{A}/none"), no_content())]);
    eval_frame(&mut h, 0, "navigation.navigate('/none', { state: 'old' }).finished.catch(() => {})");
    eval(&mut h, "document.querySelector('iframe').srcdoc = 'x'");
    assert_eq!(eval_frame(&mut h, 0, "return [location.href, navigation.currentEntry?.getState() ?? null]"), r#"["about:srcdoc",null]"#);
}

#[test]
fn a_navigate_event_has_the_entries_of_its_form() {
    let body = format!("{NAV}<form id=f method=post action=/2><input name=q value=one></form><form id=g method=post action=/3 target=w><input name=q value=two></form><iframe name=w src=/f></iframe>");
    let watch = "const tell = (name) => (e) => { log.push(name + ' ' + (e.formData && [...e.formData].join())); e.preventDefault(); }; navigation.onnavigate = tell('page'); frames[0].navigation.onnavigate = tell('frame')";
    for code in ["f.submit(); g.submit()", "g.submit(); f.submit()", "f.submit(); new FormData(g)"] {
        let mut h = open(&format!("{A}/"), doc(&body), &[(&format!("{A}/f"), doc(""))]);
        eval(&mut h, watch);
        eval(&mut h, &format!("const f = document.getElementById('f'), g = document.getElementById('g'); {code}"));
        let log = eval(&mut h, "return log");
        assert!(log.contains("page q,one"), "{code}: {log}");
        assert!(!log.contains("page q,two"), "{code}: {log}");
    }
}

#[test]
fn a_javascript_url_for_another_window_needs_the_policy_of_the_caller() {
    for code in ["w.location = URL_", "w.location.href = URL_", "w.location.replace(URL_)", "w.location.assign(URL_)", "w.document.location = URL_", "w.open(URL_, '_self')"] {
        for (policy, ran) in [("", "1"), ("script-src 'nonce-n'", "0")] {
            let mut h = page(policy, "<iframe src=/f></iframe>", &[(&format!("{A}/f"), doc(""))]);
            eval(&mut h, &format!("globalThis.ran = 0; const w = frames[0], URL_ = 'javascript:void(parent.ran = 1)'; {code}"));
            assert_eq!(eval(&mut h, "return ran"), ran, "{code} with {policy:?}");
            assert_eq!(violations(&mut h).is_empty(), policy.is_empty(), "{code} with {policy:?}");
        }
    }
}

#[test]
fn the_navigation_api_does_not_run_a_javascript_url() {
    let mut h = site(&[]);
    eval(&mut h, "globalThis.ran = 0; note('n', navigation.navigate('javascript:void(ran = 1)'))");
    assert_eq!(eval(&mut h, "return [ran, log.sort()]"), r#"[0,["n committed NotSupportedError","n finished NotSupportedError"]]"#);
}

#[test]
fn a_handler_whose_promise_throws_ends_the_navigation() {
    let mut h = site(&[]);
    eval(&mut h, "navigation.onnavigate = (e) => e.intercept({ handler() { const p = Promise.resolve(1); Object.defineProperty(p, 'constructor', { get() { throw new RangeError('no'); } }); return p; } }); note('n', navigation.navigate('#x'))");
    assert_eq!(eval(&mut h, "return [navigation.transition, log.some((l) => l.startsWith('n finished'))]"), "[null,true]");
}

#[test]
fn a_precommit_handler_redirects_push_state() {
    let mut h = site(&[]);
    eval(&mut h, "navigation.onnavigate = (e) => e.intercept({ precommitHandler(c) { c.redirect('#other'); } }); history.pushState('s', '', '#first')");
    assert_eq!(eval(&mut h, "return [location.hash, navigation.entries().length]"), r##"["#other",2]"##);
}

/// The results are those of Chrome: the document has its new entry at once, and the traversal goes from there.
#[test]
fn a_change_of_the_history_goes_before_a_traversal_that_waits() {
    for (code, want) in [
        ("history.back(); history.replaceState('r', '', '#r')", "#0 #1* #r 1"),
        ("history.back(); history.pushState('p', '', '#p')", "#0 #1* #2 #p 1"),
        ("navigation.back(); history.replaceState('r', '', '#r')", "#0 #1* #r 1"),
        ("navigation.back(); history.pushState('p', '', '#p')", "#0 #1* #2 #p 1"),
        ("history.back(); navigation.navigate('#n')", "#0 #1* #2 #n 1"),
        ("history.go(-2); history.replaceState('r', '', '#r'); history.pushState('p', '', '#p')", "#0* #1 #r #p 0"),
        ("history.replaceState('a', '', '#a'); history.back(); history.replaceState('r', '', '#r')", "#0 #1* #r 1"),
        ("history.back(); history.back(); history.replaceState('r', '', '#r')", "#0* #1 #r 0"),
        ("history.back(); history.back(); history.pushState('r', '', '#r')", "#0* #1 #2 #r 0"),
        // Another action is between the two.
        ("history.back(); window.print(); history.replaceState('r', '', '#r')", "#0 #1* #r 1"),
    ] {
        let mut h = site(&[]);
        eval(&mut h, "history.replaceState('0', '', '#0'); history.pushState('1', '', '#1'); history.pushState('2', '', '#2')");
        eval(&mut h, code);
        let list = eval(&mut h, "const keys = new Set(navigation.entries().map((e) => e.key)); return navigation.entries().map((e) => new URL(e.url).hash + (e === navigation.currentEntry ? '*' : '')).join(' ') + ' ' + history.state + (keys.size === navigation.entries().length ? '' : ' one key two times')");
        assert_eq!(list, format!("\"{want}\""), "{code}");
    }
    // The entry of the traversal went away.
    let mut h = site(&[]);
    eval(&mut h, "history.pushState('1', '', '#1')");
    eval(&mut h, "history.back()");
    eval(&mut h, "note('n', navigation.forward()); history.pushState('p', '', '#p')");
    assert_eq!(eval(&mut h, "return [location.hash, navigation.entries().length, log.length]"), r##"["#p",2,2]"##);
}

#[test]
fn a_replacement_after_a_fragment_keeps_one_key_for_each_entry() {
    let mut h = site(&[]);
    eval(&mut h, "navigation.currentEntry.key; location.hash = 'x'; history.replaceState('s', '')");
    assert_eq!(eval(&mut h, "return [navigation.entries().length, new Set(navigation.entries().map((e) => e.key)).size]"), "[2,2]");
}

#[test]
fn a_foreign_frame_does_not_hide_the_changes_of_the_cookies_of_the_page() {
    let files = [("https://b.test/f", doc("<script>cookieStore.onchange = () => {};</script>"))];
    let mut h = open("https://a.test/", doc("<iframe src='https://b.test/f'></iframe>"), &files);
    h.page.eval("globalThis.log = []; cookieStore.onchange = (e) => { log.push(e.changed.map((c) => c.name).join()); }; 0").unwrap();
    h.page.eval_in_frame(0, "for (let i = 0; i < 3000; i++) document.cookie = 'a=' + i + '; SameSite=None; Secure'; 0").unwrap();
    h.page.eval("document.cookie = 'mine=1'; 0").unwrap();
    settle(&mut h);
    assert_eq!(eval(&mut h, "return log"), r#"["mine"]"#);
}

#[test]
fn an_attack_does_not_run_text_without_a_trusted_type() {
    let prepare = "globalThis.ran = []; globalThis.fails = (f) => { try { return 'ok ' + f(); } catch (e) { return e.name; } }";
    let tools = "const w = frames[0], wd = w.document; const d = document.getElementById('d'); const add = (n) => d.appendChild(document.createElement(n)); const set = (P, n) => Object.getOwnPropertyDescriptor(P.prototype, n).set;";
    for (name, code) in [
        ("ONCLICK", "d.setAttribute('ONCLICK', 'ran.push(1)'); return d.outerHTML"),
        ("attr.nodeValue", "const a = document.createAttribute('onclick'); d.setAttributeNode(a); a.nodeValue = 'ran.push(1)'; return d.outerHTML"),
        ("attr.textContent", "const a = document.createAttribute('onclick'); d.setAttributeNode(a); a.textContent = 'ran.push(1)'; return d.outerHTML"),
        ("setNamedItemNS", "const a = document.createAttributeNS(null, 'onclick'); a.value = 'ran.push(1)'; d.attributes.setNamedItemNS(a); return d.outerHTML"),
        ("xlink any prefix", "const s = document.createElementNS('http://www.w3.org/2000/svg', 'script'); s.setAttributeNS('http://www.w3.org/1999/xlink', 'zz:href', 'data:text/javascript,ran.push(1)'); d.append(s); return s.outerHTML"),
        ("svg script href", "const s = document.createElementNS('http://www.w3.org/2000/svg', 'script'); s.setAttribute('href', 'data:text/javascript,ran.push(1)'); d.append(s); return s.outerHTML"),
        ("svg baseVal", "const s = document.createElementNS('http://www.w3.org/2000/svg', 'script'); s.href.baseVal = 'data:text/javascript,ran.push(1)'; d.append(s); return s.outerHTML"),
        ("svg text", "const s = document.createElementNS('http://www.w3.org/2000/svg', 'script'); s.textContent = 'ran.push(1)'; d.append(s); return s.outerHTML"),
        ("svg append text", "const s = document.createElementNS('http://www.w3.org/2000/svg', 'script'); s.append('ran.push(1)'); d.append(s); return s.outerHTML"),
        ("base textContent", "const s = document.createElement('script'); set(Node, 'textContent').call(s, 'ran.push(1)'); d.append(s); return 0"),
        ("base innerText", "const s = document.createElement('script'); set(HTMLElement, 'innerText').call(s, 'ran.push(1)'); d.append(s); return 0"),
        ("innerHTML on script", "const s = document.createElement('script'); s.innerHTML = 'ran.push(1)'; d.append(s); return 0"),
        ("outerText", "const s = add('script'); const i = s.appendChild(document.createElement('i')); i.outerText = 'ran.push(1)'; return s.outerHTML"),
        ("clone", "const s = wd.createElement('script'); s.text = 'parent.ran.push(1);ran.push(1)'; d.append(s.cloneNode(true)); d.append(document.importNode(s, true)); return 0"),
        ("adopt", "const s = wd.createElement('script'); s.text = 'ran.push(1)'; d.append(s); return 0"),
        ("nested adopt", "const x = wd.createElement('div'); x.innerHTML = '<p onclick=\"ran.push(1)\">x</p>'; d.append(x); x.firstChild.click(); return x.outerHTML"),
        ("exec html", "d.contentEditable = true; d.focus(); d.textContent = 'x'; getSelection().selectAllChildren(d); const r = []; for (const n of ['insertHTML', ' insertHTML', 'insertHTML ', 'INSERTHTML', '\\u0131nsertHTML', '\\u0130nsertHTML', 'in\\u017fertHTML', 'insertHTML\\0']) r.push(fails(() => document.execCommand(n, false, '<img onerror=ran.push(1) src=x>'))); return d.innerHTML"),
        ("DOMParser", "return fails(() => new DOMParser().parseFromString('<p>', 'text/html'))"),
        ("DOMParser xml", "return fails(() => new DOMParser().parseFromString('<p/>', 'text/xml'))"),
        ("parseHTMLUnsafe", "return [fails(() => Document.parseHTMLUnsafe('<p>')), fails(() => d.setHTMLUnsafe('<p>')), fails(() => d.attachShadow({ mode: 'open' }).setHTMLUnsafe('<p>'))]"),
        ("shadow innerHTML", "const r = add('div').attachShadow({ mode: 'open' }); return [fails(() => { r.innerHTML = '<p>'; }), r.childNodes.length]"),
        ("other doc write", "const o = document.implementation.createHTMLDocument(''); return [fails(() => o.write('<p>')), fails(() => o.body.innerHTML = '<p>'), fails(() => o.body.setAttribute('onclick', '1'))]"),
        ("functions", "return [fails(() => Function('1')), fails(() => (async () => {}).constructor('1')), fails(() => (function* () {}).constructor('1')), fails(() => setTimeout('1')), fails(() => setInterval('1')), fails(() => eval('1')), fails(() => (0, eval)('1')), fails(() => new ShadowRealm().evaluate('1')), fails(() => Reflect.construct(Function, ['1'])), fails(() => ['1'].map(eval)), fails(() => ['1'].map(Function))]"),
        ("two parts", "const s = document.createElement('script'); const p = trustedTypes.createPolicy('p', { createScript: (x) => x }); s.text = p.createScript('/*'); s.append('*/ran.push(1)'); d.append(s); return s.text"),
        ("split", "const s = document.createElement('script'); const p = trustedTypes.createPolicy('p', { createScript: (x) => x }); s.text = p.createScript('//x ran.push(1)'); s.firstChild.replaceData(0, 4, ''); d.append(s); return s.text"),
        ("order", "const s = document.createElement('script'); const p = trustedTypes.createPolicy('p', { createScript: (x) => x }); s.text = p.createScript('//x ran.push(1)'); d.append(s); s.firstChild.data = 'ran.push(1)'; s.remove(); d.append(s); return s.text"),
        ("src swap", "const s = document.createElement('script'); const p = trustedTypes.createPolicy('p', { createScriptURL: (x) => x }); s.src = p.createScriptURL('data:text/javascript,1'); s.append('ran.push(1)'); s.removeAttribute('src'); d.append(s); return 0"),
        ("srcdoc", "const f = add('iframe'); return [fails(() => { f.srcdoc = '<p>'; }), fails(() => f.setAttribute('srcdoc', 'x')), fails(() => f.setAttributeNS(null, 'srcdoc', 'x')), fails(() => f.setAttribute('SRCDOC', 'x'))]"),
        ("object", "return [fails(() => { add('object').data = 'x'; }), fails(() => { add('embed').src = 'x'; }), fails(() => add('object').setAttribute('codebase', 'x'))]"),
        ("js url", "const a = add('a'); a.href = 'javascript:ran.push(1)'; a.click(); const f = add('form'); f.action = 'javascript:ran.push(1)'; f.submit(); const b = add('iframe'); b.src = 'javascript:parent.ran.push(1)'; return 0"),
        ("animate handler", "const p = trustedTypes.createPolicy('p', { createHTML: (x) => x }); d.innerHTML = p.createHTML('<svg><rect><set attributeName=onclick to=ran.push(1)></set></rect></svg>'); d.querySelector('rect').dispatchEvent(new Event('click')); return 0"),
    ] {
        let mut h = page("require-trusted-types-for 'script'; trusted-types p default", "<div id=d></div><iframe name=w src=/f></iframe>", &[(&format!("{A}/f"), doc("<div id=d></div>"))]);
        eval(&mut h, prepare);
        let result = h.page.eval(&format!("JSON.stringify((() => {{ {tools} {code} }})() ?? null)")).unwrap_or_default();
        settle(&mut h);
        assert_eq!(eval(&mut h, "return ran"), "[]", "{name}: {result}");
        assert!(!result.contains("\"ok "), "{name}: {result}");
    }
}

#[test]
fn an_entry_of_the_metrics_shows_no_node_of_a_shadow_tree() {
    let mut h = page("", "<style>body{margin:0}</style><div id=host style='width:200px;height:100px'></div><script>const r = document.getElementById('host').attachShadow({ mode: 'closed' }); r.innerHTML = '<p id=secret elementtiming=q style=\"margin:0;height:50px\">secret text</p><button id=inner>go</button>'; globalThis.inner = r; globalThis.got = []; for (const type of ['event', 'first-input', 'largest-contentful-paint', 'layout-shift']) new PerformanceObserver((l) => got.push(...l.getEntries().flatMap((e) => [e.target, e.element, ...(e.sources ?? []).map((s) => s.node)]).map((n) => n?.id ?? null))).observe({ type, buffered: true, durationThreshold: 16 });</script>", &[]);
    h.click(10.0, 60.0);
    h.clock.advance(2000.0);
    eval(&mut h, "inner.getElementById('secret').style.marginTop = '70px'");
    h.page.display_list();
    settle(&mut h);
    let got = eval(&mut h, "return got");
    assert!(!got.contains("secret") && !got.contains("inner"), "{got}");
}

#[test]
fn the_metrics_of_removed_nodes_give_no_node() {
    let mut h = page("", "<style>p{margin:0}</style><div id=d></div><img id=i src=/i.svg elementtiming=y>", &[(&format!("{A}/i.svg"), svg())]);
    eval(&mut h, "globalThis.bad = 0; globalThis.obs = new PerformanceObserver((l) => { for (const e of l.getEntries()) for (const n of [e.element, ...(e.sources ?? []).map((s) => s.node)]) if (n && !n.isConnected) bad++; }); for (const type of ['layout-shift', 'largest-contentful-paint', 'paint']) obs.observe({ type, buffered: true })");
    for i in 0..12 {
        h.page.eval(&format!("document.getElementById('d').style.paddingTop = '{}px'; document.getElementById('d').innerHTML = '<p>' + 'text '.repeat({i} + 3) + '</p><p>tail</p>'; 0", i * 7 % 50)).unwrap();
        h.page.pump();
        h.clock.advance(16.0);
        h.page.display_list();
        // The nodes go away, and the collector runs.
        h.page.eval("document.getElementById('d').innerHTML = ''; (() => { let g = []; for (let i = 0; i < 20000; i++) g.push({ i }); })(); performance.getEntries(); new PerformanceObserver(() => {}).observe({ type: 'layout-shift', buffered: true }); 0").unwrap();
    }
    settle(&mut h);
    assert_eq!(eval(&mut h, "return bad"), "0");
}

#[test]
fn a_listener_that_navigates_again_ends() {
    let mut h = site(&[(&format!("{A}/2"), doc(NAV))]);
    for code in [
        "navigation.onnavigate = () => { navigation.navigate('#' + Math.random()); }; navigation.navigate('#x')",
        "navigation.onnavigate = (e) => { e.intercept({ handler() { navigation.navigate('#' + Math.random()); } }); }; navigation.navigate('#x')",
        "navigation.onnavigate = null; navigation.oncurrententrychange = () => { history.replaceState(1, ''); }; history.replaceState(1, '')",
        "navigation.oncurrententrychange = null; navigation.onnavigateerror = () => { navigation.navigate('#' + Math.random()); }; navigation.onnavigate = (e) => e.preventDefault(); navigation.navigate('#x')",
        "navigation.onnavigateerror = null; navigation.onnavigate = (e) => e.signal.addEventListener('abort', () => navigation.navigate('#q')); navigation.navigate('/2'); navigation.navigate('/2')",
    ] {
        h.page.set_step_budget(3_000_000);
        // The step budget or the limit of the stack can end the script.
        let _ = h.page.eval(code);
        for _ in 0..5 {
            h.page.pump();
        }
        assert!(h.page.history().0.len() <= 50, "{code}");
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n as u64) as usize
    }

    fn of<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())]
    }
}

/// The scripts that each document of the random test runs. `mine` is the origin of the document: each state has it.
const TOOLS: &str = r##"<style>@keyframes k { to { opacity: 0 } } p { margin: 0 }</style><div id=d><p id=p elementtiming=x>text</p></div><a id=l href=/2>AAAA</a><a id=o href=http://b.test/>BBBB</a>
<form id=f method=post action=/2 target=_self><input name=q value=1><button id=b name=s>go</button></form><script>
var mine = location.origin, left = 40, depth = 0, problems = [];
const el = (id) => document.getElementById(id) ?? document.body ?? document.documentElement;
const at = (list, i) => list[i % list.length];
const quiet = (r) => { if (r?.committed) { r.committed.catch(() => {}); r.finished.catch(() => {}); } };
const state = () => ({ origin: mine, n: Math.random() });
const look = () => {
  const own = (s) => s === undefined || s === null || s.origin === mine;
  const list = navigation.entries();
  if (!own(navigation.currentEntry?.getState()) || !own(history.state) || !list.every((e) => own(e.getState()) && (e.url === null || new URL(e.url).origin === mine || /^(about|data):/.test(e.url)))) problems.push('state of another origin');
  if (new Set(list.map((e) => e.key)).size !== list.length || list.some((e, i) => e.index !== i)) problems.push('names ' + list.map((e) => [e.key.slice(0, 4), e.id.slice(0, 4), e.index, e.url].join(' ')).join('; '));
  performance.getEntries().forEach((e) => { e.element; e.target; e.sources?.map((s) => s.node); JSON.stringify(e); });
};
function act(n) {
  if (depth > 3 || left-- <= 0) return;
  depth++;
  try { at(ACTS, n)(Math.floor(Math.random() * 1000)); } catch (e) { if (!(e instanceof DOMException || e instanceof TypeError || e instanceof RangeError || e instanceof SyntaxError || e instanceof EvalError)) problems.push(String(e?.stack ?? e)); } finally { depth--; }
}
const next = () => act(Math.floor(Math.random() * 1000));
const ACTS = [
  () => quiet(navigation.navigate('#' + left, { state: state(), info: 1 })),
  () => quiet(navigation.navigate('/2', { state: state() })),
  () => quiet(navigation.navigate('http://b.test/', { state: state(), history: 'replace' })),
  () => quiet(navigation.navigate('/r', { state: state() })),
  () => quiet(navigation.navigate('/none', { state: state() })),
  () => quiet(navigation.navigate('about:blank', { state: state() })),
  () => quiet(navigation.reload({ state: state() })),
  (i) => quiet(navigation.traverseTo(at(navigation.entries(), i).key)),
  () => quiet(navigation.back()), () => quiet(navigation.forward()),
  () => navigation.updateCurrentEntry({ state: state() }),
  () => history.pushState(state(), '', '#p' + left), () => history.replaceState(state(), ''), (i) => history.go(i % 5 - 2),
  () => { location.href = '/1'; }, () => { location.hash = left; }, () => location.reload(), () => location.replace('http://b.test/'),
  () => stop(), () => window.stop(),
  () => { document.open(); document.write('<div id=d>again</div><script>1<\/script>'); if (left % 2) document.close(); },
  () => document.write('<p>more'),
  () => el('f').submit(), () => el('f').requestSubmit(el('b')), () => { el('f').target = at(['w', '_self', '_parent', '_top'], left); el('f').submit(); },
  () => { const f = document.createElement('iframe'); f.name = 'w'; f.src = at(['/f', 'http://b.test/', 'about:blank', '/none'], left); if (document.querySelectorAll('iframe').length < 4) document.body.append(f); },
  () => document.querySelector('iframe')?.remove(),
  () => { const f = document.querySelector('iframe'); if (f) f.srcdoc = '<p>srcdoc'; }, () => { const f = document.querySelector('iframe'); if (f) f.src = '/f?' + left; },
  () => { const w = frames[0]; quiet(w.navigation.navigate('#x', { state: state() })); }, () => { frames[0].location = '/f'; }, () => frames[0].document.open(), () => frames[0].stop(),
  () => { navigation.onnavigate = (e) => { next(); if (e.canIntercept) e.intercept({ handler: () => { next(); return new Promise((r) => setTimeout(r, left % 30)); } }); }; },
  () => { navigation.onnavigate = (e) => { if (e.cancelable && e.canIntercept) e.intercept({ precommitHandler(c) { next(); if (left % 2) c.redirect('#red' + left, { state: state() }); return left % 3 ? Promise.resolve() : Promise.reject(new TypeError('no')); }, focusReset: 'manual' }); }; },
  () => { navigation.onnavigate = (e) => { e.signal.onabort = next; next(); e.preventDefault(); }; }, () => { navigation.onnavigate = null; },
  () => { navigation.oncurrententrychange = next; for (const e of navigation.entries()) e.ondispose = next; navigation.onnavigateerror = next; navigation.onnavigatesuccess = next; },
  () => { onpagehide = next; onbeforeunload = next; onpopstate = next; onhashchange = next; },
  () => { for (const type of ['layout-shift', 'largest-contentful-paint', 'event', 'paint', 'resource', 'navigation']) new PerformanceObserver((l) => { l.getEntries().forEach((e) => e.element); if (left % 4 === 0) next(); }).observe({ type, buffered: true }); },
  () => { el('d').replaceChildren(); }, () => { el('p').remove(); performance.getEntries(); }, () => { el('d').style.paddingTop = left + 'px'; }, () => { el('d').innerHTML = '<p>' + 'word '.repeat(left) + '<img src=/i.svg>'; },
  () => { trustedTypes.createPolicy('default', { createHTML(s) { next(); return s; }, createScript(s) { next(); return s; }, createScriptURL(s) { next(); return s; } }); },
  () => { el('d').setHTML('<p id=p onclick=next()>x<template><b></b></template><a href="javascript:next()">x</a>', { sanitizer: { removeElements: ['b'] } }); },
  () => { const s = document.createElement('script'); s.text = 'next()'; document.body.append(s); }, () => { el('d').setAttribute('onclick', 'next()'); el('d').click(); }, () => setTimeout('next()', left),
  () => { new ReportingObserver((l) => { next(); }, { buffered: true }).observe(); const m = document.createElement('meta'); m.httpEquiv = 'Content-Security-Policy'; m.content = "require-trusted-types-for 'script'"; document.head.append(m); },
  () => { new URLPattern({ pathname: '/:a(\\d+)?/*' }).exec(location.href); }, () => { let g = []; for (let i = 0; i < 30000; i++) g.push({ i }); },
  () => Promise.resolve().then(next), () => setTimeout(next, left % 20), look,
];
</script>"##;

fn mix(seed: u64) -> Result<(), String> {
    let mut r = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let policy = r.of(&["", "", "require-trusted-types-for 'script'"]);
    let page_of = || with_policy(doc(TOOLS), policy);
    let files: Vec<(String, ScriptedResponse)> = vec![
        (format!("{A}/2"), page_of()), (format!("{A}/f"), page_of()), (format!("{B}/"), doc(TOOLS)), (format!("{A}/r"), ScriptedResponse::redirect(302, "http://b.test/")),
        (format!("{A}/none"), ScriptedResponse::new(204, "text/plain", b"")), (format!("{B}/none"), ScriptedResponse::new(204, "text/plain", b"")), (format!("{B}/2"), doc(TOOLS)), (format!("{B}/1"), doc(TOOLS)), (format!("{B}/f"), doc(TOOLS)),
        (format!("{A}/i.svg"), svg()),
    ];
    let files: Vec<(&str, ScriptedResponse)> = files.iter().map(|(u, r)| (u.as_str(), r.clone())).collect();
    let mut h = open(&format!("{A}/1"), page_of(), &files);
    h.net.respond("POST", &format!("{A}/2"), page_of());
    h.page.set_step_budget(20_000_000);
    for _ in 0..40 {
        let n = r.below(1000);
        // A document without the tools came: the host goes back to the first one.
        if h.page.eval("typeof act").is_ok_and(|t| t != "function") && r.below(3) == 0 {
            h.page.navigate(&format!("{A}/1"));
            settle(&mut h);
        }
        match r.below(12) {
            0..=5 => drop(h.page.eval(&format!("left = 40; act({n}); act({n} * 7); 0"))),
            6 | 7 => drop(h.page.eval_in_frame(r.below(3), &format!("left = 40; act({n}); act({n} * 7); 0"))),
            8 => drop(if r.below(2) == 0 { h.page.go_back() } else { h.page.go_forward() }),
            9 => h.click(r.below(400) as f32, r.below(100) as f32),
            10 => h.page.reload(),
            _ => h.page.stop(),
        }
        for _ in 0..r.below(4) {
            h.clock.advance(r.of(&[0.0, 5.0, 16.0, 40.0]));
            h.page.pump();
            h.page.display_list();
        }
        if r.below(4) == 0 {
            h.page.check_incremental()?;
        }
        let look = "JSON.stringify((typeof look === 'function' ? (look(), problems) : []))";
        let mut seen = vec![h.page.eval(look)];
        seen.extend((0..3).map(|i| h.page.eval_in_frame(i, look)));
        for text in seen.into_iter().flatten() {
            if text != "[]" {
                return Err(text);
            }
        }
        let (count, index) = (h.page.history().0.len(), h.page.history().1);
        if index >= count || count > 50 {
            return Err(format!("{index} of {count}"));
        }
    }
    Ok(())
}

/// Mixes the interfaces with navigations, `document.open`, frames, and the removal of nodes. `MIX_SEED` and `MIX_COUNT`
/// select other runs.
#[test]
fn a_random_mix_of_the_interfaces_keeps_the_rules() {
    let env = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let (first, count) = (env("MIX_SEED").unwrap_or(5150), env("MIX_COUNT").unwrap_or(20));
    for seed in first..first + count {
        if let Err(e) = mix(seed) {
            panic!("seed {seed}: {}", e.chars().take(600).collect::<String>());
        }
    }
}
