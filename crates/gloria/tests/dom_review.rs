//! The attack tests of an independent review of XPath, the resource entries of the performance timeline, the hit test of
//! scripts, the properties that refer to elements, `showPicker`, and the event `formdata`.

mod common;

use common::{harness, Harness};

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
    let mixed = "const top = e(H, 'q', [null, 'x']); top.append(e(H, 'r', [null, 'y'], [null, 'z'])); found('(. | @x | r/@*)/descendant-or-self::node()', top)";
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
