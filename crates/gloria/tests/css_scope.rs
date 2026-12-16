//! `@scope` (CSS Cascade 6, section 2.5), `selector()` and `font-format()` in a condition of `@supports`, and
//! `revert-layer`. The expected values of the tables come from Chrome.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// The elements of the page: `r` (`.a`) has `b` (`.b`), which has `p` (`.t`) with the span `s`, and `l` (`.lim`). `l`
/// has `q` (`.t`) and `r2` (`.a`), and `r2` has `w` (`.t`).
const PAGE: &str = "<!DOCTYPE html><style id=st></style><div id=r class=a><div class=b id=b><p id=p class=t>x<span id=s></span></p>\
    <div class=lim id=l><p id=q class=t></p><div class=a id=r2><p id=w class=t></p></div></div></div></div>\
    <script>const st = document.getElementById('st');
    const values = () => ['r', 'b', 'p', 's', 'l', 'q', 'r2', 'w'].map((i) => getComputedStyle(document.getElementById(i)).zIndex.replace('auto', '-')).join(' ');</script>";

/// The `z-index` of the elements `r b p s l q r2 w`.
const CASES: &[(&str, &str)] = &[
    (r##"@scope (.a) { .t { z-index:1 } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) to (.lim) { .t { z-index:1 } .lim {z-index:3} }"##, "- - 1 - - - - 1"),
    (r##"@scope (.a) to (:scope > .b) { * { z-index:1 } }"##, "- - - - - - - 1"),
    (r##"@scope (.a) to (> .b) { * { z-index:1 } }"##, "- - - - - - - 1"),
    (r##"@scope (.a) to (.a) { * { z-index:1 } }"##, "- 1 1 1 1 1 - 1"),
    (r##"@scope (.a) to (:scope) { * { z-index:1 } }"##, "- - - - - - - -"),
    (r##"@scope (.a) { .a { z-index:1 } }"##, "- - - - - - 1 -"),
    (r##"@scope (.a) { :scope { z-index:1 } }"##, "1 - - - - - 1 -"),
    (r##"@scope (.a) { > .b { z-index:1 } }"##, "- 1 - - - - - -"),
    (r##"@scope (.a) { & { z-index:1 } }"##, "1 - - - - - 1 -"),
    (r##"@scope (.a) { & .t { z-index:1 } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { & > .b { z-index:1 } }"##, "- 1 - - - - - -"),
    (r##"@scope (.a) { :scope + p, :scope .t { z-index:1 } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.b) { .a .t { z-index:1 } }"##, "- - - - - - - 1"),
    (r##"@scope (.b) { .a :scope .t { z-index:1 } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { .t { z-index:1 } } @scope (.b) { .t { z-index:2 } }"##, "- - 2 - - 2 - 1"),
    (r##"@scope (.b) { .t { z-index:2 } } @scope (.a) { .t { z-index:1 } }"##, "- - 2 - - 2 - 1"),
    (r##"@scope (.a) { .t { z-index:1 } } .t { z-index:2 }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { & .t { z-index:1 } } .t { z-index:2 } :where(.b) .t {z-index:3}"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { :scope .t { z-index:1 } } .t { z-index:2 }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { > .b { z-index:1 } } .b { z-index:2 }"##, "- 1 - - - - - -"),
    (r##"@scope (.a) { :scope > .b { z-index:1 } } .b { z-index:2 }"##, "- 1 - - - - - -"),
    (r##"@scope (.a) { @scope (.b) { .t { z-index:1 } } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { @scope (:scope > .b) to (.a) { .t { z-index:1 } } }"##, "- - 1 - - 1 - -"),
    (r##"@scope (.a) { @scope (> .b) { .t { z-index:1 } } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { @scope (& > .b) { .t { z-index:1 } } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { @media all { .t { z-index:1 } } @layer x { .t { z-index:9 } } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { z-index: 5; .t { z-index:1 } }"##, "5 - 1 - - 1 5 1"),
    (r##"@scope (.a, .zz::before) { .t { z-index:1 } }"##, "- - - - - - - -"),
    (r##"@scope (.a) to (!) { .t { z-index:1 } }"##, "- - - - - - - -"),
    (r##"@scope (.a::before) { .t { z-index:1 } }"##, "- - - - - - - -"),
    (r##"@scope () { .t { z-index:1 } }"##, "- - - - - - - -"),
    (r##"@scope (!) { .t { z-index:1 } }"##, "- - - - - - - -"),
    (r##"@scope to (.lim) { .t { z-index:1 } }"##, "- - - - - - - -"),
    (r##"@scope{ .t { z-index:1 } :scope{z-index:2} }"##, "- - - - - - - -"),
    (r##"@scope (.a) { .t::before { content:"x"; } #q, ! { z-index:1} }"##, "- - - - - - - -"),
    (r##"@SCOPE (.a)  TO  ( .lim ) { .t { z-index:1 } }"##, "- - 1 - - - - 1"),
    (r##"@scope (.a){.t{z-index:1}} @scope (.a){.t{z-index:2}}"##, "- - 2 - - 2 - 2"),
    (r##"@scope (.a) { .t { z-index:1 !important } } .t { z-index:2 !important }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (#r) to (.lim) { .t { z-index:1 } } @scope (#r2) to (.x) { .t { z-index:2 } }"##, "- - 1 - - - - 2"),
    (r##"@scope (.a) { :is(:scope, .lim) > .t { z-index:1 } }"##, "- - - - - 1 - 1"),
    (r##"@scope (.a) { .t:not(:scope .a .t) { z-index:1 } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { .t:has(> span) { z-index:1 } :scope:has(> .b) { z-index:2 } }"##, "2 - 1 - - - - -"),
    (r##"@scope (.b) { @scope { .t { z-index:1 } } }"##, "- - - - - - - -"),
    (r##"@scope (.a) { .t:nth-child(1 of :scope .t) { z-index:1 } }"##, "- - 1 - - 1 - 1"),
    (r##"@scope (.a) { .b { z-index:1 } z-index: 5; } .b { z-index: 0 }"##, "5 1 - - - - 5 -"),
    (r##"@scope (.a) { a:hover { z-index:1 } .t { z-index:2 } }"##, "- - 2 - - 2 - 2"),
];

#[test]
fn the_rules_of_a_scope() {
    let mut h = harness(PAGE);
    let mut bad = Vec::new();
    for (css, expected) in CASES {
        let got = eval(&mut h, &format!("st.textContent = {css:?}; values()"));
        if got != *expected {
            bad.push(format!("{css}\n    expected {expected}\n    got      {got}"));
        }
        h.page.check_incremental().unwrap_or_else(|e| panic!("{css}: {e}"));
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

/// Without a start, the root is the parent element of the element of the sheet.
#[test]
fn a_scope_without_a_start() {
    let mut h = harness(
        "<!DOCTYPE html><div id=a><style id=st>@scope to (.x) { p { z-index: 1 } :scope { z-index: 2 } }</style><p id=p></p><div class=x><p id=x></p></div></div>\
         <div id=b><p id=q></p></div>",
    );
    let js = "['a', 'p', 'x', 'b', 'q'].map((i) => getComputedStyle(document.getElementById(i)).zIndex).join(' ')";
    assert_eq!(eval(&mut h, js), "2 1 auto auto auto");
    eval(&mut h, "document.getElementById('b').append(document.getElementById('st'))");
    assert_eq!(eval(&mut h, js), "auto auto auto 2 1");
    h.page.check_incremental().unwrap();
    // The root of an adopted sheet is the root element.
    eval(&mut h, "document.getElementById('st').remove(); { const s = new CSSStyleSheet(); s.replaceSync('@scope { :scope { z-index: 7 } #p { z-index: 3 } }'); document.adoptedStyleSheets = [s]; }");
    assert_eq!(eval(&mut h, js), "auto 3 auto auto auto");
    assert_eq!(eval(&mut h, "getComputedStyle(document.documentElement).zIndex"), "7");
}

#[test]
fn a_scope_in_a_shadow_tree() {
    let html = |css: &str| {
        format!(
            "<!DOCTYPE html><style>p {{ z-index: auto }}</style><div id=h1 class=c><b id=light></b></div><div id=h2></div><script>
             for (const id of ['h1', 'h2']) {{ document.getElementById(id).attachShadow({{ mode: 'open' }}).innerHTML =
               `<style>{css}</style><p id=p><slot></slot></p><div class=in><style>@scope {{ i {{ z-index: 8 }} }}</style><i id=i part=i></i></div><i id=o></i>`; }}
             const z = (h, i) => getComputedStyle(document.getElementById(h).shadowRoot.getElementById(i)).zIndex;</script>"
        )
    };
    // The host can be the scoping root: with `:host`, or without a start.
    for css in ["@scope (:host) { p { z-index: 1 } :scope { z-index: 2 } }", "@scope { p { z-index: 1 } :scope { z-index: 2 } }"] {
        let mut h = harness(&html(css));
        assert_eq!(eval(&mut h, "[z('h1', 'p'), z('h2', 'p'), getComputedStyle(h1).zIndex, getComputedStyle(h2).zIndex, z('h1', 'i'), z('h2', 'i'), z('h1', 'o')].join(' ')"), "1 1 2 2 8 8 auto", "{css}");
        h.page.check_incremental().unwrap();
    }
    let mut h = harness(&html("@scope (:host(.c)) { p { z-index: 1 } } @scope (p) { ::slotted(b) { z-index: 4 } } @scope (.in) { ::slotted(b) { z-index: 5 } }"));
    assert_eq!(eval(&mut h, "[z('h1', 'p'), z('h2', 'p'), getComputedStyle(light).zIndex].join(' ')"), "1 auto 4");
    eval(&mut h, "h1.className = ''; h2.className = 'c'");
    assert_eq!(eval(&mut h, "[z('h1', 'p'), z('h2', 'p'), getComputedStyle(light).zIndex].join(' ')"), "auto 1 4");
    h.page.check_incremental().unwrap();
    // A scope of the document has a part through its host.
    eval(&mut h, "{ const s = document.createElement('style'); s.textContent = '@scope (.c) { :scope::part(i) { z-index: 6 } }'; document.head.append(s); }");
    assert_eq!(eval(&mut h, "[z('h1', 'i'), z('h2', 'i')].join(' ')"), "8 6");
}

/// A change of an element that a start or a limit reads gives new styles to the descendants.
#[test]
fn a_change_of_a_root_or_of_a_limit() {
    let mut h = harness(PAGE);
    eval(&mut h, "st.textContent = '@scope (.a) to (.lim, [data-x]) { .t { z-index: 1 } }'; values()");
    for (js, expected) in [
        ("r.className = ''", "- - - - - - - 1"),
        ("r.className = 'a'", "- - 1 - - - - 1"),
        ("l.className = ''", "- - 1 - - 1 - 1"),
        ("b.dataset.x = ''", "- - - - - - - 1"),
        // A limit is a descendant of the root: the root itself is not one here.
        ("b.className = 'a'; r2.className = ''", "- - 1 - - 1 - 1"),
        ("delete b.dataset.x", "- - 1 - - 1 - 1"),
        ("l.append(p)", "- - 1 - - 1 - 1"),
        ("document.body.append(p)", "- - - - - 1 - 1"),
    ] {
        assert_eq!(eval(&mut h, &format!("{js}; values()")), expected, "{js}");
        h.page.check_incremental().unwrap_or_else(|e| panic!("{js}: {e}"));
    }
}

/// Many scopes and many nested roots do not multiply the work.
#[test]
fn nested_scopes_have_a_bounded_cost() {
    let depth = 300;
    let css: String = (0..20).map(|_| "@scope (.a) to (.no) {").collect::<String>() + ".t { z-index: 3 }" + &"}".repeat(20);
    let html = format!("<!DOCTYPE html><style>{css}</style>{}<p class=t id=p></p>", "<div class='a t'>".repeat(depth));
    let start = std::time::Instant::now();
    let mut h = harness(&html);
    assert_eq!(eval(&mut h, "getComputedStyle(document.getElementById('p')).zIndex"), "3");
    assert!(start.elapsed().as_secs_f64() < 20.0, "{:?}", start.elapsed());
}

#[test]
fn the_rule_object() {
    let mut h = harness(PAGE);
    eval(&mut h, "st.textContent = '@scope (.a)  to ( .lim ) { .t { z-index: 1 } } @scope { } @scope to (:scope > .b){}'; var [x, y, w] = st.sheet.cssRules;");
    for (js, expected) in [
        ("x instanceof CSSScopeRule && x instanceof CSSGroupingRule && x instanceof CSSRule", "true"),
        ("[x.start, x.end, y.start, y.end, w.start, w.end].map(String).join('|')", ".a|.lim|null|null|null|:scope > .b"),
        ("x.cssRules.length + ' ' + x.cssRules[0].selectorText + ' ' + (x.cssRules[0].parentRule === x)", "1 .t true"),
        ("x.insertRule('> .b { z-index: 4 }', 1) + ' ' + x.cssRules[1].selectorText + ' ' + values()", "1 > .b - 4 1 - - - - 1"),
        ("x.cssRules[0].style.zIndex = 6; values()", "- 4 6 - - - - 6"),
        ("x.deleteRule(0); values()", "- 4 - - - - - -"),
        ("try { x.deleteRule(3) } catch (e) { e.name }", "IndexSizeError"),
        ("try { x.insertRule('a') } catch (e) { e.name }", "SyntaxError"),
        ("try { x.insertRule('@import url(a);') } catch (e) { e.name }", "HierarchyRequestError"),
        ("Object.prototype.toString.call(x)", "[object CSSScopeRule]"),
        ("try { new CSSScopeRule() } catch (e) { e.name }", "TypeError"),
        ("st.sheet.insertRule('@scope (.a) { :scope { z-index: 9 } }', 0); values()", "9 4 - - - - 9 -"),
    ] {
        assert_eq!(eval(&mut h, js), expected, "{js}");
    }
}

#[test]
fn a_selector_in_a_condition() {
    let mut h = harness(PAGE);
    for (condition, expected) in [
        ("selector(a)", true),
        ("selector(a > b:hover)", true),
        ("selector(a::before)", true),
        ("selector(a:has(> b))", true),
        ("selector(:is(a, b):not(.c))", true),
        ("selector(:host(.a)::part(x))", true),
        ("selector(::part(x))", true),
        ("selector(::slotted(p))", true),
        ("selector(:nth-child(2n + 1 of .a))", true),
        ("selector(a, b)", false),
        ("selector(> a)", false),
        ("selector()", false),
        ("selector(::foo)", false),
        ("selector(:foo)", false),
        ("selector(:is(:foo))", false),
        // These selectors parse, and no element matches them.
        ("selector(::-webkit-foo)", false),
        ("selector(a::first-line)", false),
        ("selector(:not(:indeterminate))", false),
        // The engine has no nested style rules.
        ("selector(&)", false),
        ("font-tech(color-COLRv1)", false),
        ("font-tech(foo)", false),
        ("font-format(svg)", false),
        ("font-format('woff2')", false),
        ("not selector(::foo)", true),
        ("not (foo(a))", true),
        ("not foo(a)", true),
        ("(selector(a))", true),
        ("selector(a) and (color: red)", true),
        ("selector(a) and (not (color: red))", false),
        ("selector(a) or", false),
        ("(color: red) and (color: blue) or (color: green)", false),
        ("((color: red) and (color: blue)) or (x: y)", true),
        ("not (color: red) and (x: y)", false),
        ("color: red", true),
    ] {
        assert_eq!(eval(&mut h, &format!("CSS.supports({condition:?})")), expected.to_string(), "{condition}");
        let js = format!("st.textContent = '#r {{ z-index: 1 }} @supports ' + {condition:?} + ' {{ #r {{ z-index: 2 }} }}'; getComputedStyle(r).zIndex");
        let in_sheet = expected && condition != "color: red";
        assert_eq!(eval(&mut h, &js), if in_sheet { "2" } else { "1" }, "{condition}");
    }
}

#[test]
fn revert_layer() {
    let mut h = harness(PAGE);
    for (css, expected) in [
        ("@layer x { #r { z-index: 1 } } @layer y { #r { z-index: 2; z-index: revert-layer } }", "1"),
        ("@layer x { #r { z-index: 1 } } #r { z-index: revert-layer }", "1"),
        ("@scope (.a) { :scope { z-index: revert-layer } } @layer x { #r { z-index: 5 } }", "5"),
        ("#r { z-index: revert-layer }", "auto"),
    ] {
        assert_eq!(eval(&mut h, &format!("st.textContent = {css:?}; getComputedStyle(r).zIndex")), expected, "{css}");
    }
    assert_eq!(eval(&mut h, "CSS.supports('color', 'revert-layer')"), "true");
}

/// In the selector functions of the DOM, `:scope` is the element of the call.
#[test]
fn the_scope_element_of_the_dom_functions() {
    let mut h = harness(PAGE);
    for (js, expected) in [
        ("b.querySelector(':scope > .t').id", "p"),
        ("[...b.querySelectorAll(':scope > *')].map((e) => e.id).join(' ')", "p l"),
        ("b.querySelector(':scope')", "null"),
        ("b.matches(':scope') + ' ' + b.matches(':scope > *')", "true false"),
        ("p.closest(':scope > .t, .b').id + ' ' + p.closest(':scope').id", "b p"),
        ("document.querySelector(':scope').tagName", "HTML"),
        ("[...document.querySelectorAll(':scope > body > div')].map((e) => e.id).join(' ')", "r"),
        ("[...r2.querySelectorAll(':not(:scope .t)')].length + ' ' + [...b.querySelectorAll('.a .t')].map((e) => e.id).join(' ')", "0 p q w"),
    ] {
        assert_eq!(eval(&mut h, js), expected, "{js}");
    }
}
