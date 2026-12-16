//! The attack tests of an independent review of XPath, the resource entries of the performance timeline, the hit test of
//! scripts, the properties that refer to elements, `showPicker`, and the event `formdata`.

mod common;

use common::{empty, harness, Harness, ORIGIN, PLAIN};
use gloria::host::ScriptedResponse;
use gloria::navigate::PageEvent;

const B: &str = "http://b.test";

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

// ---- XPath ----

/// The random expressions with another value than in Chrome. The root of an attribute (`/` in a predicate of an attribute)
/// is the attribute in Chrome, but the parent of an attribute is its element (XPath 1.0, section 5.3).
const ROOT_OF_ATTRIBUTE: &[&str] = &[
    "0 e61 ((.//preceding::node()/@u:x | //descendant::B)//.)[last()][//@x] => l @67",
    "1 doc .//../@u:*[position() mod 2 = 1][.//processing-instruction('p')[last()]//preceding::u:* | /../node()[position()>=2]] => l",
    "51 e56 //@y[not(//u:*[last()-1])] => l",
];

/// Each value is the value of Chrome, with the reason in the standard.
#[test]
fn the_names_and_the_attributes_in_an_html_document() {
    let mut h = harness(DOC);
    let make = "const H = 'http://www.w3.org/1999/xhtml', e = (ns, name, ...attrs) => { const n = document.createElementNS(ns, name); for (const [ns, a] of attrs) n.setAttributeNS(ns, a, ''); return n; };
        const found = (x, n) => { const r = document.evaluate(x, n, () => 'urn:u', 7), l = []; for (let i = 0; i < r.snapshotLength; i++) l.push(r.snapshotItem(i).nodeName); return l.join(); }; 0";
    js(&mut h, make);
    for (x, node, want) in [
        // A name without a prefix is the name of an HTML element, also if an element has no namespace.
        ("self::c", "e(null, 'c')", ""),
        ("self::c", "e(H, 'C')", "C"),
        // The name of an attribute of an HTML element is in lower case, as in `getAttribute`.
        ("@X", "e(H, 'q', [null, 'x'], [null, 'X'])", "x"),
        ("@x[last()]", "e(H, 'q', [null, 'x'], [null, 'X'])", "x"),
        ("@X", "e(H, 'q', [null, 'X'])", ""),
        ("@X", "e('urn:s', 'q', [null, 'X'], [null, 'x'])", "X"),
        ("@u:X", "e(H, 'q', ['urn:u', 'u:x'], ['urn:u', 'u:X'])", "u:X"),
        // An attribute is in its own axis `descendant-or-self`, also if its element is in the set.
        ("(. | @x)//.", "e(H, 'q', [null, 'x'])", "Q,x"),
        ("(. | @x)/descendant::node()", "e(H, 'q', [null, 'x'])", ""),
    ] {
        assert_eq!(js(&mut h, &format!("found('{x}', {node})")), want, "{x} {node}");
    }
    let mixed = "const first = e(H, 'q', [null, 'x']); first.append(e(H, 'r', [null, 'y'], [null, 'z'])); found('(. | @x | r/@*)/descendant-or-self::node()', first)";
    assert_eq!(js(&mut h, mixed), "Q,x,R,y,z");
}

/// The page makes small documents and expressions from a fixed seed, and it writes the value of each one. `xpath.txt` has
/// the lines of Chrome 159.
#[test]
fn random_expressions_have_the_values_of_chrome() {
    let mut h = harness(include_str!("dom_review/xpath.html"));
    let got = js(&mut h, "document.getElementById('out').textContent");
    let wrong: Vec<String> = got.lines().zip(include_str!("dom_review/xpath.txt").lines()).filter(|(a, b)| a != b && !ROOT_OF_ATTRIBUTE.iter().any(|x| a.starts_with(x))).map(|(a, b)| format!("got  {a}\nwant {b}")).collect();
    assert!(wrong.is_empty(), "{} lines\n{}", wrong.len(), wrong[..wrong.len().min(40)].join("\n"));
    assert_eq!(got.lines().count(), 3000);
}

const DOC: &str = "<!doctype html><title>t</title><body><script>
    // `count` elements in the body, `depth` elements in each other, and a shadow tree with `count` elements.
    const flat = (count) => { let s = ''; for (let i = 0; i < count; i++) s += '<a></a>'; document.body.innerHTML = s; };
    const deep = (depth) => { document.body.textContent = ''; let at = document.body; for (let i = 0; i < depth; i++) at = at.appendChild(document.createElement('b')); };
    const run = (x, context = document, resolver = null) => document.evaluate(x, context, resolver, 7).snapshotLength;
    const error = (f) => { try { f(); return 'ok'; } catch (e) { return e.name; } };</script>";

/// A budget of two million steps stops each expression: its work is more than ten times this number.
#[track_caller]
fn stops(h: &mut Harness, what: &str, code: &str) {
    h.page.set_step_budget(2_000_000);
    let got = h.page.eval(code);
    h.page.set_step_budget(200_000_000);
    assert!(got.is_err(), "{what}: {got:?}");
}

#[test]
fn a_long_expression_counts_its_work_for_each_node() {
    let mut h = harness(DOC);
    js(&mut h, "flat(6000); 0");
    stops(&mut h, "operators", "run(`//a[${'1+'.repeat(10000)}1 = 0]`)");
    stops(&mut h, "conditions", "run(`//a[${'0 or '.repeat(10000)}0]`)");
    stops(&mut h, "predicates", "run(`//a${'[true()]'.repeat(8000)}`)");
    stops(&mut h, "numbers", "run(`//a${'[1]'.repeat(20000)}`.replace('//a', '//a/self::a'))");
    stops(&mut h, "a text", "run(`//a['${'x'.repeat(60000)}' and 0]`)");
    stops(&mut h, "a name", "{ const n = 'x'.repeat(60000); document.body.textContent = ''; const e = document.createElement(n); for (let i = 0; i < 6000; i++) document.body.append(e.cloneNode()); run('//' + n.toUpperCase()); }");
    assert_eq!(js(&mut h, "flat(5); run('//a')"), "5");
}

#[test]
fn the_way_through_a_deep_tree_counts_as_steps() {
    let mut h = harness(DOC);
    js(&mut h, "deep(8000); 0");
    // No node of the two axes is there, but the search goes up through the ancestors of each node.
    stops(&mut h, "following", "run('//b/following::*[1]')");
    stops(&mut h, "preceding", "run('//b/preceding::b[1]')");
}

#[test]
fn the_search_for_an_id_counts_as_steps() {
    let mut h = harness(DOC);
    js(&mut h, "flat(6000); const host = document.createElement('div'), root = host.attachShadow({ mode: 'open' }); root.innerHTML = document.body.innerHTML; const inner = root.firstChild; 0");
    stops(&mut h, "a shadow tree", "run(\"//a[id('none')]\", inner)");
    js(&mut h, "for (let i = 0; i < 2; i++) document.body.appendChild(document.createElement('i')).id = 'two'; const el = document.body.firstChild; el.setAttribute('aria-activedescendant', 'two'); 0");
    stops(&mut h, "two elements", "run(\"//a[id('two')]\")");
    stops(&mut h, "getElementById", "for (let i = 0; i < 6000; i++) document.getElementById('two')");
    stops(&mut h, "getElementById in a shadow tree", "for (let i = 0; i < 6000; i++) root.getElementById('two')");
    stops(&mut h, "an ARIA property", "for (let i = 0; i < 6000; i++) el.ariaActiveDescendantElement");
    assert_eq!(js(&mut h, "[document.getElementById('two') === document.body.lastChild.previousSibling, el.ariaActiveDescendantElement.id, root.getElementById('two')].join()"), "true,two,");
}

#[test]
fn the_attributes_count_for_each_language_test() {
    let mut h = harness(DOC);
    js(&mut h, "flat(1); { let s = '<p'; for (let i = 0; i < 8000; i++) s += ' a' + i; document.body.innerHTML = s + '>'; } 0");
    stops(&mut h, "lang", "run(\"//@*[lang('en')]\")");
}

/// Two million steps are the work of some milliseconds. Each input must not need more than the limit in seconds.
fn within(h: &mut Harness, seconds: f64, code: &str) -> String {
    let start = std::time::Instant::now();
    let out = js(h, code);
    let limit = if cfg!(debug_assertions) { seconds * 20.0 } else { seconds };
    let time = start.elapsed().as_secs_f64();
    assert!(std::env::var_os("GLORIA_GC_STRESS").is_some() || time < limit, "{code}: {time} s");
    out
}

#[test]
fn long_namespaces_and_many_prefixes_need_little_time() {
    let mut h = harness(DOC);
    let code = "{ const ns = 'urn:' + 'x'.repeat(4 << 20); document.body.textContent = ''; const e = document.createElementNS(ns, 'a');
        for (let i = 0; i < 20000; i++) document.body.append(e.cloneNode()); globalThis.ns = ns; run('//n:a', document, () => ns); }";
    assert_eq!(within(&mut h, 2.0, code), "20000");
    // 8000 prefixes. The expression fails because there is no resolver, so a loop can parse it again and again.
    let code = "{ const l = []; for (let i = 0; i < 8000; i++) l.push(`p${i}:*`); const x = l.join('|'); for (let i = 0; i < 100; i++) error(() => document.createExpression(x)); error(() => document.createExpression(x)); }";
    assert_eq!(within(&mut h, 2.0, code), "NamespaceError");
}

#[test]
fn many_small_lists_and_texts_stay_below_the_heap_limit() {
    let mut h = harness(DOC);
    js(&mut h, "flat(4000); const wide = Array(16000).fill('//a').join('|'); 0");
    h.page.set_step_budget(4_000_000_000);
    h.page.set_heap_limit(48 << 20);
    assert_eq!(js(&mut h, "error(() => run(wide))"), "RangeError");
    // One text of 4000 bytes in 12000 elements that are in each other is the text of each one.
    js(&mut h, "document.body.textContent = ''; { let at = document.body; for (let i = 0; i < 12000; i++) { at = at.appendChild(document.createElement('b')); at.append('x'); } at.append('y'.repeat(4000)); } 0");
    assert_eq!(js(&mut h, "error(() => run('id(//b)'))"), "RangeError");
    assert_eq!(js(&mut h, "error(() => document.evaluate('//b[position() < 20000] = //b/text()', document))"), "RangeError");
}

// ---- The resource entries ----

fn settle(h: &mut Harness) {
    for _ in 0..8 {
        h.settle();
    }
}

/// A page whose document is `html`. `prepare` sets the responses of the resources.
fn open(html: &str, prepare: impl Fn(&Harness)) -> Harness {
    let mut h = empty();
    prepare(&h);
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html(&format!("<!doctype html>{html}")));
    h.page.navigate(&format!("{ORIGIN}/"));
    settle(&mut h);
    h
}

const NAMES: &str = "performance.getEntriesByType('resource').map((e) => e.name.replace(location.origin, '')).sort().join(' ')";

/// The initial value of a registered property of a sheet of another origin is a text of that sheet.
#[test]
fn a_registered_property_of_a_closed_sheet_gives_no_entry() {
    let css = "@property --p { syntax: '*'; inherits: false; initial-value: url(http://b.test/p.png) } div { background: var(--p) }";
    let mut h = open(&format!("<link rel=stylesheet href={B}/a.css><div id=d>x</div>"), |h| {
        h.net.respond("GET", &format!("{B}/a.css"), ScriptedResponse::new(200, "text/css", css.as_bytes()));
    });
    assert!(h.net.requests().iter().any(|r| r.url.ends_with("/p.png")), "the page loads the image");
    assert_eq!(js(&mut h, NAMES), "http://b.test/a.css");
}

/// Fetch Standard, "TAO check": the header is a list with quoted strings ("get, decode, and split").
#[test]
fn a_quoted_text_of_timing_allow_origin_is_one_value() {
    let mut h = open("<p>", |_| {});
    let a = format!("{B}/a");
    for (value, shown) in [("\"x, *, y\"", false), ("\"x\", *", true), ("*, \"x", true), ("\"*\"", false), (",*,", true), ("* *", false)] {
        h.net.respond("GET", &a, ScriptedResponse::new(200, "text/plain", b"body").header("Access-Control-Allow-Origin", "*").header("Timing-Allow-Origin", value));
        js(&mut h, &format!("performance.clearResourceTimings(); fetch('{a}').then((r) => r.text()); 0"));
        settle(&mut h);
        assert_eq!(js(&mut h, "performance.getEntriesByType('resource')[0].decodedBodySize"), if shown { "4" } else { "0" }, "{value}");
    }
}

/// Each global scope has its own timeline, also for a script of another document of the origin.
#[test]
fn the_functions_of_a_frame_read_the_timeline_of_the_frame() {
    let mut h = open("<iframe id=f src=/frame></iframe>", |h| {
        h.net.respond("GET", &format!("{ORIGIN}/frame"), ScriptedResponse::html("<link rel=stylesheet href=/in.css>"));
        h.net.respond("GET", &format!("{ORIGIN}/in.css"), ScriptedResponse::new(200, "text/css", b""));
        h.net.respond("GET", &format!("{B}/next"), ScriptedResponse::html("<link rel=stylesheet href=/secret.css>"));
        h.net.respond("GET", &format!("{B}/secret.css"), ScriptedResponse::new(200, "text/css", b""));
    });
    js(&mut h, "globalThis.w = f.contentWindow; globalThis.old = w.performance; globalThis.seen = []; new w.PerformanceObserver((l) => seen.push(...l.getEntries())).observe({ type: 'resource' }); 0");
    assert_eq!(js(&mut h, &format!("old.getEntriesByType('resource').map((e) => e.name.replace(location.origin, '')) + ' ' + {NAMES}")), "/in.css /frame");
    // The frame shows a document of another origin now. The old objects give nothing of it.
    js(&mut h, "w.location = 'http://b.test/next'; 0");
    settle(&mut h);
    assert!(h.net.requests().iter().any(|r| r.url.ends_with("/secret.css")));
    let code = "const names = (l) => l.map((e) => e.name.replace(location.origin, '')).join();
        [names(old.getEntriesByType('resource')), names(seen), (() => { try { return f.contentWindow.performance; } catch (e) { return e.name; } })(), names(performance.getEntriesByType('resource'))].join(' ')";
    assert_eq!(js(&mut h, code), "/in.css  SecurityError /frame");
}

// ---- showPicker ----

/// A frame of another origin can open the picker of a file control. The control must not get another type before the
/// page opens the picker.
#[test]
fn a_control_that_changes_its_type_opens_no_other_picker() {
    for (frame, ty, want) in [("sandbox='allow-scripts'", "date", 0), ("sandbox='allow-scripts'", "file", 1), ("sandbox='allow-scripts'", "color", 1), ("", "date", 1)] {
        let body = format!("<style>body{{margin:0}}</style><button style='width:100px;height:30px'>b</button><input id=i type=file><script>document.querySelector('button').onclick = () => {{ i.showPicker(); i.type = '{ty}'; i.getBoundingClientRect(); }}</script>");
        let mut h = harness(&format!("<!doctype html>{PLAIN}<iframe {frame} style='position:absolute;left:0;top:0;border:0;width:200px;height:100px' srcdoc=\"{body}\"></iframe>"));
        settle(&mut h);
        h.click(10.0, 10.0);
        settle(&mut h);
        let asked = h.page.take_events().into_iter().filter(|e| matches!(e, PageEvent::PickerRequested { .. })).count();
        assert_eq!(asked, want, "{frame} {ty}");
    }
}

// ---- formdata ----

/// A listener removes the form and submits another form, whose listener makes garbage. The page reads the first form
/// after that: the collector must not free it before the submission ends.
#[test]
fn the_collector_does_not_free_a_form_during_its_submission() {
    // Each safepoint collects with GLORIA_GC_STRESS: little garbage is sufficient.
    let garbage = if std::env::var_os("GLORIA_GC_STRESS").is_some() { 100 } else { 1_000_000 };
    for (event, attr) in [("formdata", ""), ("submit", ""), ("invalid", "required")] {
        let mut h = harness(&format!("<!doctype html>{PLAIN}<form id=f action=/n><input name=a {attr}></form><form id=g action=/g><input name=x></form>"));
        js(&mut h, &format!("globalThis.log = []; globalThis.weak = new WeakRef(f);
            f.addEventListener('{event}', () => {{ f.remove(); g.requestSubmit(); }}, true);
            g.onsubmit = (e) => {{ e.preventDefault(); log.push(weak.deref() ? 'there' : 'gone'); for (let i = 0; i < {garbage}; i++) ({{ a: [i] }}); g.requestSubmit(); }}; 0"));
        let form = h.id("f");
        h.page.submit_form(form, None);
        // A form submits nothing in its own `submit` event, as in Chrome.
        assert_eq!(js(&mut h, "log.join()"), "there", "{event}");
        settle(&mut h);
        assert_eq!(h.net.requests().len(), 0, "{event}");
    }
}

/// Two forms whose listeners submit the other form. The page must not run the two listeners again and again.
#[test]
fn two_forms_that_submit_each_other_come_to_an_end() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<form id=f action=/f></form><form id=g action=/g></form>"));
    for name in ["f", "g"] {
        h.net.respond("GET", &format!("{ORIGIN}/{name}?"), ScriptedResponse { status: 204, ..ScriptedResponse::html("") });
    }
    js(&mut h, "globalThis.n = 0; f.onformdata = () => { n++; g.submit(); }; g.onformdata = () => { n++; f.submit(); }; f.submit(); 0");
    settle(&mut h);
    let count: u32 = js(&mut h, "n").parse().unwrap_or(0);
    assert!(count <= 1000, "{count}");
}

/// The listener changes the form before the request: the request has the values of the form after the event.
#[test]
fn the_listener_changes_the_form() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<form id=f action=/n><input name=a value=1></form>"));
    js(&mut h, "f.onformdata = (e) => { f.action = '/other'; e.formData.delete('a'); e.formData.append('b\\u0000', 'x'); location.hash = '#h'; }; f.submit(); 0");
    settle(&mut h);
    let urls: Vec<String> = h.net.requests().into_iter().map(|r| r.url).collect();
    assert_eq!(urls, vec![format!("{ORIGIN}/other?b%00=x")]);
}

// ---- The properties that refer to elements ----

#[test]
fn a_reference_does_not_show_an_element_of_a_closed_tree_or_of_another_document() {
    let mut h = harness("<!doctype html><div id=host></div><p id=p></p><iframe id=f srcdoc='<i id=in></i>'></iframe>");
    settle(&mut h);
    let code = "{
        const root = host.attachShadow({ mode: 'closed' }), names = (l) => l === null ? null : l.map((e) => e.id).join('+');
        root.innerHTML = '<b id=b><s id=s></s></b>';
        const p = document.getElementById('p'), b = root.firstChild, s = b.firstChild, inner = f.contentDocument.getElementById('in'), out = [];
        // The code of the tree sets its element. The code outside sees nothing, also with the functions of another realm.
        p.ariaLabelledByElements = [b, host]; p.ariaActiveDescendantElement = s; p.ariaOwnsElements = [inner];
        const get = Object.getOwnPropertyDescriptor(f.contentWindow.Element.prototype, 'ariaLabelledByElements').get;
        out.push(names(p.ariaLabelledByElements), p.ariaActiveDescendantElement, names(p.ariaOwnsElements), names(get.call(p)), p.getAttribute('aria-labelledby') === '');
        // An element in the tree can refer to the elements around it.
        s.ariaLabelledByElements = [b, p, host, inner]; out.push(names(s.ariaLabelledByElements));
        // The reference follows the element.
        host.after(b); out.push(names(p.ariaLabelledByElements), p.ariaActiveDescendantElement.id, names(s.ariaLabelledByElements));
        // The element goes to the document of the frame, and the one of the frame comes here.
        f.contentDocument.body.append(b); document.body.append(inner);
        out.push(names(p.ariaLabelledByElements), p.ariaActiveDescendantElement, names(p.ariaOwnsElements), names(s.ariaLabelledByElements));
        // A copy has no elements, and each write of the attribute removes them.
        const copy = p.cloneNode(); document.body.append(copy); out.push(names(copy.ariaOwnsElements), copy.getAttribute('aria-owns') === '');
        for (const change of [() => p.setAttribute('aria-owns', ''), () => p.setAttributeNS(null, 'aria-owns', ''), () => { p.getAttributeNode('aria-owns').value = ''; }, () => p.toggleAttribute('aria-owns'), () => p.removeAttribute('aria-owns'), () => { p.ariaOwnsElements = null; }]) {
            p.ariaOwnsElements = [inner]; out.push(names(p.ariaOwnsElements)); change(); out.push(p.ariaOwnsElements === null ? 'null' : names(p.ariaOwnsElements) || 'none');
        }
        out.join();
    }";
    assert_eq!(js(&mut h, code), "host,,,host,true,b+p+host,b+host,s,b+p+host,host,,in,b,,true,in,none,in,none,in,none,in,null,in,null,in,null");
}

/// A reference is weak in the standard ("explicitly set attr-elements"): an element that went away does not stay.
#[test]
fn a_reference_that_no_script_can_read_again_is_not_a_leak_of_steps() {
    let mut h = harness(DOC);
    js(&mut h, "flat(3000); const el = document.body.firstChild, all = [...document.body.children]; 0");
    // The walk of each element to its root is work: the list has 3000 elements.
    stops(&mut h, "the list", "el.ariaOwnsElements = all; for (let i = 0; i < 1000; i++) el.ariaOwnsElements");
    js(&mut h, "deep(3000); const low = [...document.querySelectorAll('b')]; const high = low[0]; 0");
    stops(&mut h, "the depth", "high.ariaOwnsElements = low; for (let i = 0; i < 5; i++) high.ariaOwnsElements");
}

// ---- elementsFromPoint ----

#[test]
fn a_closed_tree_does_not_show_in_the_hit_list() {
    let mut h = harness("<!doctype html><style>body{margin:0}div{width:50px;height:50px}</style><div id=host></div><div id=two></div>");
    let code = "{
        const make = (host, html) => { const r = host.attachShadow({ mode: 'closed' }); r.innerHTML = html; return r; };
        const root = make(host, `<style>i{display:block;width:50px;height:50px;position:relative}i::after{content:'';position:absolute;inset:0}</style><i id=i><svg id=s width=50 height=50 style='display:block'><rect id=r width=50 height=50 /></svg></i>`);
        const other = make(two, '<u id=u style=\"display:block;height:50px\">text</u>');
        const at = (r, x, y) => r.elementsFromPoint(x, y).map((e) => e.id || e.localName).join('+');
        // The tree of `two` is not around the tree of `host`: it sees the host.
        [at(document, 5, 5), at(root, 5, 5), at(other, 5, 5), at(document, 5, 55), at(root, 5, 55), at(other, 5, 55), document.elementFromPoint(5, 5).id, other.elementFromPoint(5, 5).id, root.elementFromPoint(5, 55).id].join();
    }";
    assert_eq!(js(&mut h, code), "host+body+html,i+r+s+i+host+body+html,host+body+html,two+body+html,two+body+html,u+two+body+html,host,host,two");
}

/// A change of the style before each call makes a layout for each call. The layout counts as steps.
#[test]
fn a_layout_for_each_hit_test_counts_as_steps() {
    let mut h = harness(DOC);
    js(&mut h, "flat(5000); document.body.style.display = 'grid'; const el = document.body.firstChild; 0");
    h.page.set_step_budget(20_000_000);
    for name in ["elementsFromPoint", "elementFromPoint"] {
        let got = h.page.eval(&format!("for (let i = 0; i < 3000; i++) {{ el.style.width = i % 9 + 1 + 'px'; document.{name}(1, 1); }}"));
        assert!(got.is_err(), "{name}: {got:?}");
    }
}

/// The function of one document and the shadow root of another document: the layout is not the one of the root.
#[test]
fn a_shadow_root_of_another_document_gives_no_element() {
    let mut h = harness("<!doctype html><div style='height:90px'>x</div><iframe id=f srcdoc='<div id=host style=height:90px></div>'></iframe>");
    settle(&mut h);
    let code = "{
        const root = f.contentDocument.getElementById('host').attachShadow({ mode: 'open' }); root.innerHTML = '<b>text</b>';
        const own = document.createElement('div').attachShadow({ mode: 'open' });
        [ShadowRoot.prototype.elementsFromPoint.call(root, 20, 20).length, ShadowRoot.prototype.elementFromPoint.call(root, 20, 20), own.elementsFromPoint(20, 20).length,
            root.elementsFromPoint(20, 20).length > 2, Document.prototype.elementsFromPoint.call(f.contentDocument, 20, 20).length].join();
    }";
    assert_eq!(js(&mut h, code), "0,,0,true,0");
}

// ---- The receivers and the arguments ----

/// Each new member with a wrong `this`, a proxy, and an object with the prototype of the interface.
#[test]
fn a_member_with_a_wrong_receiver_is_an_error() {
    let mut h = open(&format!("<link rel=stylesheet href={ORIGIN}/a.css><p id=p>"), |h| {
        h.net.respond("GET", &format!("{ORIGIN}/a.css"), ScriptedResponse::new(200, "text/css", b""));
    });
    let code = "{
        const entry = performance.getEntriesByType('resource')[0], result = document.evaluate('//p', document, null, 7), out = [];
        const members = [[XPathResult, result], [XPathEvaluator, new XPathEvaluator()], [XPathExpression, new XPathEvaluator().createExpression('1')], [PerformanceResourceTiming, entry],
            [FormDataEvent, new FormDataEvent('x', { formData: new FormData() })]];
        for (const [C, good] of members) {
            for (const [key, d] of Object.entries(Object.getOwnPropertyDescriptors(C.prototype))) {
                if (key === 'constructor' || (!d.get && typeof d.value !== 'function')) continue;
                for (const bad of [undefined, null, {}, Object.create(C.prototype), new Proxy(good, {}), C.prototype, p, document, 1]) {
                    try { const v = (d.get ?? d.value).call(bad, p, p, null); out.push(`${C.name}.${key}: ${v}`); } catch (e) { if (!(e instanceof TypeError)) out.push(`${C.name}.${key}: ${e}`); }
                }
            }
        }
        const element = ['ariaOwnsElements', 'ariaActiveDescendantElement'].map((k) => Object.getOwnPropertyDescriptor(Element.prototype, k));
        const attempts = {
            refs: () => element[0].get.call({}), ref: () => element[1].get.call(document), setRefs: () => element[0].set.call(new Proxy(p, {}), [p]), proxy: () => { p.ariaOwnsElements = [new Proxy(p, {})]; },
            text: () => { p.ariaOwnsElements = [document.createTextNode('x')]; }, one: () => { p.ariaActiveDescendantElement = {}; }, notList: () => { p.ariaOwnsElements = 3; },
            picker: () => HTMLInputElement.prototype.showPicker.call(p), select: () => HTMLSelectElement.prototype.showPicker.call(document.createElement('input')),
            data: () => new FormData(p), submitter: () => new FormData(document.createElement('form'), p), points: () => Document.prototype.elementsFromPoint.call(p, 1, 1), shadow: () => ShadowRoot.prototype.elementsFromPoint.call(document, 1, 1),
            entry: () => new PerformanceResourceTiming(), result: () => new XPathResult(), expression: () => new XPathExpression(), context: () => document.evaluate('1', {}), event: () => new FormDataEvent('x'), list: () => new FormDataEvent('x', { formData: {} }),
        };
        for (const [name, f] of Object.entries(attempts)) { try { f(); out.push(name); } catch (e) { if (!(e instanceof TypeError)) out.push(name + ' ' + e.name); } }
        out.join('; ');
    }";
    assert_eq!(js(&mut h, code), "");
}

/// A script changes the prototypes of the usual classes. The interfaces do not see it.
#[test]
fn a_changed_prototype_gives_nothing_and_changes_nothing() {
    let mut h = open(&format!("<link rel=stylesheet href={B}/a.css><p id=p><form id=f><input name=a value=1>"), |h| {
        h.net.respond("GET", &format!("{B}/a.css"), ScriptedResponse::new(200, "text/css", b""));
    });
    let code = "{
        const seen = [];
        for (const key of [0, 1, 2, 3, 'name', 'entryType', 'ready', 'prefix']) Object.defineProperty(Object.prototype, key, { set(v) { seen.push(key); }, get() { return undefined; }, configurable: true });
        for (const P of [Array.prototype, Map.prototype, WeakMap.prototype, String.prototype]) {
            for (const key of Reflect.ownKeys(P)) {
                const old = Object.getOwnPropertyDescriptor(P, key).value;
                if (typeof old === 'function' && key !== 'constructor' && key !== Symbol.iterator) P[key] = function (...a) { seen[seen.length] = String(key); return Reflect.apply(old, this, a); };
            }
        }
        seen.length = 0;
        const r = document.evaluate('//x:p | //p', document, (x) => 'http://www.w3.org/1999/xhtml', 7); r.snapshotItem(0);
        const it = document.evaluate('//p', document, null, 4); it.iterateNext(); it.invalidIteratorState;
        performance.getEntriesByType('resource')[0].toJSON(); performance.getEntriesByType('resource')[0].transferSize;
        document.elementsFromPoint(1, 1); p.ariaOwnsElements = [p]; p.ariaOwnsElements; p.ariaActiveDescendantElement = p;
        f.onformdata = (e) => { e.formData; }; new FormData(f).get('a'); try { f.elements; document.createElement('input').showPicker(); } catch {}
        const all = seen.length; String(all) + (all ? ' ' + seen[0] : '');
    }";
    assert_eq!(js(&mut h, code), "0");
}

// ---- The requests that a policy blocks ----

#[test]
fn a_blocked_request_gives_no_fact_of_its_redirect() {
    let mut h = empty();
    let (go, secret) = (format!("{ORIGIN}/go"), format!("{B}/secret?token=1"));
    h.net.respond("GET", &format!("{ORIGIN}/"), ScriptedResponse::html("<!doctype html><script>0</script>").header("Content-Security-Policy", "connect-src 'self'"));
    h.net.respond("GET", &go, ScriptedResponse::redirect(302, &secret));
    h.net.respond("GET", &secret, ScriptedResponse::new(200, "text/plain", b"x").header("Access-Control-Allow-Origin", "*").header("Timing-Allow-Origin", "*"));
    h.page.navigate(&format!("{ORIGIN}/"));
    settle(&mut h);
    js(&mut h, "globalThis.got = []; new PerformanceObserver((l) => got.push(...l.getEntries())).observe({ type: 'resource' }); for (const u of ['/go', 'http://b.test/direct']) fetch(u).catch(() => 0); 0");
    settle(&mut h);
    let all = js(&mut h, "JSON.stringify(got.concat(performance.getEntriesByType('resource')).map((e) => [e.name, e.responseStatus, e.transferSize, e.redirectStart, e.redirectEnd, e.contentType]))");
    assert!(!all.contains("secret") && !all.contains("token"), "{all}");
    assert!(!all.contains("302") && !all.contains("text/plain"), "{all}");
    assert!(!h.net.requests().iter().any(|r| r.url.starts_with(B)), "the policy blocks the two requests");
}

// ---- FormData ----

#[test]
fn a_form_data_with_many_entries_stays_below_the_limits() {
    let mut h = harness(DOC);
    js(&mut h, "{ const f = document.createElement('form'); f.id = 'f'; for (let i = 0; i < 3000; i++) { const x = document.createElement('input'); x.name = 'n' + i; x.value = 'v'; f.append(x); } document.body.append(f); } 0");
    stops(&mut h, "new FormData", "for (let i = 0; i < 100000; i++) new FormData(f)");
    let mut h = harness(&format!("<!doctype html>{PLAIN}<form id=f method=post action=/n><input name=a></form>"));
    h.page.set_message_limit(1 << 20);
    js(&mut h, "f.onformdata = (e) => { const t = 'x'.repeat(1 << 16); for (let i = 0; i < 64; i++) e.formData.append('k', t); }; f.submit(); 0");
    settle(&mut h);
    assert_eq!(h.net.requests().len(), 0, "the body is above the limit of the messages");
}

/// A listener that always submits again, and one that navigates: the page comes to an end and follows the last navigation.
#[test]
fn a_listener_that_submits_again_or_navigates() {
    let mut h = harness(&format!("<!doctype html>{PLAIN}<form id=f action=/n><input name=a value=1></form>"));
    h.net.respond("GET", &format!("{ORIGIN}/other"), ScriptedResponse::html("other"));
    js(&mut h, "globalThis.n = 0; f.onformdata = () => { if (n++ < 5000) { f.submit(); f.requestSubmit(); new FormData(document.createElement('form')); } }; f.submit(); 0");
    settle(&mut h);
    let urls: Vec<String> = h.net.requests().into_iter().map(|r| r.url).collect();
    assert!(urls.len() <= 1, "one navigation: {urls:?}");
}

// ---- XPath and the documents ----

/// The resolver of a script navigates, removes the frame of the context, or throws its own value.
#[test]
fn a_resolver_that_removes_the_document_is_safe() {
    let mut h = harness("<!doctype html><p id=p>text</p><iframe id=f srcdoc='<i>in</i>'></iframe>");
    settle(&mut h);
    let code = "{
        const d = f.contentDocument, w = f.contentWindow, i = d.querySelector('i'), out = [];
        const kept = d.evaluate('//i', d, null, 7), iterator = d.evaluate('//i', d, null, 4);
        out.push(d.evaluate('count(//i[self::i or self::x:i])', d, () => { f.remove(); return 'u'; }, 1).numberValue);
        out.push(kept.snapshotItem(0) === i, iterator.iterateNext() === i, iterator.invalidIteratorState, document.evaluate('string(.)', i, null, 2).stringValue);
        try { document.evaluate('//x:i', document, () => { throw p; }); } catch (e) { out.push(e === p); }
        try { document.evaluate('//x:i', document, { lookupNamespaceURI: 1 }); } catch (e) { out.push(e.name); }
        try { document.evaluate('//x:i', document, () => null); } catch (e) { out.push(e.name); }
        document.adoptNode(i); out.push(kept.snapshotItem(0) === i, iterator.invalidIteratorState);
        try { iterator.iterateNext(); } catch (e) { out.push(e.name); }
        out.join();
    }";
    assert_eq!(js(&mut h, code), "1,true,true,false,in,true,TypeError,NamespaceError,true,true,InvalidStateError");
}

// ---- The memory of the timeline ----

/// The entries are in the heap with their long names, also the ones for which no script asked.
#[test]
fn long_names_of_entries_stay_below_the_heap_limit() {
    let mut h = harness(DOC);
    js(&mut h, "0");
    h.page.set_heap_limit(32 << 20);
    let code = "performance.setResourceTimingBufferSize(1e9); new PerformanceObserver(() => 0).observe({ type: 'resource' }); const long = 'http://portal.test/?' + 'x'.repeat(1 << 19); for (let i = 0; i < 20; i++) fetch(long + (globalThis.k = (globalThis.k ?? 0) + 1)).catch(() => 0); 0";
    let mut stopped = false;
    for _ in 0..40 {
        stopped |= h.page.eval(code).is_err();
        settle(&mut h);
        stopped |= h.page.take_events().iter().any(|e| matches!(e, PageEvent::OutOfMemory { .. }));
    }
    assert!(stopped, "the entries hold 400 MB");
}
