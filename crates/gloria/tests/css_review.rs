//! Container queries, `@property`, `@scope`, the math functions, nested rules, the limits of `var()`, and the rule
//! objects: the attack tests of an independent review.

mod common;

use common::{harness, limit, Harness};
use std::time::{Duration, Instant};

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

/// A page with a style sheet and a body. The result has the time of the update.
fn styled(css: &str, body: &str) -> (Harness, Duration) {
    let mut h = harness("<!DOCTYPE html><style id=st></style><body></body>");
    eval(&mut h, &format!("document.getElementById('st').textContent = {css:?}; 0"));
    let start = Instant::now();
    eval(&mut h, &format!("document.body.innerHTML = {body:?}; 0"));
    h.settle();
    (h, start.elapsed())
}

fn color(h: &mut Harness, selector: &str) -> String {
    eval(h, &format!("getComputedStyle(document.querySelector('{selector}')).color"))
}

const RED: &str = "rgb(255, 0, 0)";

/// Each `and` copied the text of the condition before it.
#[test]
fn a_long_condition_needs_linear_time() {
    let css = format!("html {{ container-type: inline-size }} @container {}(width > 1px) {{ p {{ color: red }} }}", "(width > 1px) and ".repeat(400_000));
    let (mut h, time) = styled(&css, "<p>x</p>");
    assert_eq!(color(&mut h, "p"), RED);
    assert!(time < limit(5), "{time:?}");
}

/// Each reference that made a cycle walked over the full chain.
#[test]
fn many_cycles_of_custom_properties_need_linear_time() {
    let n = 60_000;
    let css = format!("p {{ color: var(--a1, red); {} }}", (0..n).map(|i| format!("--a{i}:var(--a{}) var(--a0);", (i + 1) % n)).collect::<String>());
    let (mut h, time) = styled(&css, &"<p>x</p>".repeat(20));
    assert_eq!(color(&mut h, "p"), RED);
    assert!(time < limit(4), "{time:?}");
}

/// Which properties are in a cycle. `c` reads a cycle, and it is in none.
#[test]
fn the_properties_of_a_cycle_have_no_value() {
    let css = "p { --a: var(--b) 1; --b: var(--x) var(--c, 2); --x: 3; --c: var(--d); --d: var(--b) var(--e); --e: 4; --f: var(--a, 5); --g: var(--g, 6); --h: var(--i); --i: var(--j) var(--h); --j: var(--j2, 7); --j2: var(--j); }";
    let (mut h, _) = styled(css, "<p>x</p>");
    assert_eq!(eval(&mut h, "[...'abcdefghij'].map((n) => getComputedStyle(document.querySelector('p')).getPropertyValue('--' + n)).join('|')"), "|||||4|5||||".replacen("|||||4", "||||4", 1));
}

/// Each `@scope` rule kept a copy of the list of its roots for each element, and it made the lists again and again when
/// they did not fit.
#[test]
fn nested_scopes_in_a_deep_tree_need_little_time() {
    let css = format!("{} p {{ color: red }} {}", "@scope (div, :scope div) to (:scope > b) {".repeat(60), "}".repeat(60));
    let (_, time) = styled(&css, &format!("{}<p>x</p>{}", "<div>".repeat(500), "</div>".repeat(500)));
    assert!(time < limit(5), "{time:?}");
}

/// The roots, the limits, and the proximity, with more nested roots than one list has.
#[test]
fn the_roots_of_a_scope_in_a_deep_tree() {
    let css = "@scope (.a) to (:scope > .stop) { p { color: red } } @scope (.b) to (.stop) { q { color: red } } @scope (.far) { i { color: red } }
               @scope (.one) { u { color: red } } @scope (.two) { u { color: blue } } @scope (.one) { @scope (:scope > .two) { s { color: red } } }";
    let deep = |n: usize, inner: &str| format!("{}{inner}{}", "<div class='a b'>".repeat(n), "</div>".repeat(n));
    let body = format!("<div class=a><div class=stop id=x><p>x</p><q>x</q></div></div><div class=a><div><div class=stop id=y><p>x</p></div></div></div><section id=z>{}</section><div class=far id=w>{}</div><div class=two id=v><div class=one><u>x</u></div></div><div class=one id=t><div class=two><s>x</s></div></div>", deep(300, "<p>x</p><q>x</q><div class=stop><q id=q>x</q></div>"), deep(40, "<i>x</i>"));
    let (mut h, _) = styled(css, &body);
    let got = eval(&mut h, "['#x p', '#x q', '#y p', '#z p', '#z q', '#q', '#w i', '#v u', '#t s'].map((s) => Number(getComputedStyle(document.querySelector(s)).color === 'rgb(255, 0, 0)')).join('')");
    assert_eq!(got, "001110111");
    assert_eq!(h.page.check_incremental(), Ok(()));
}

/// A query read a large value again for each container, and no limit counted it.
#[test]
fn a_range_query_of_a_large_value_needs_little_time() {
    let css = format!("body {{ --big: {} }} @container style(--big > 1px) {{ b {{ color: red }} }}", "1 ".repeat(900_000));
    let (_, time) = styled(&css, &"<p><b>x</b></p>".repeat(12_000));
    assert!(time < limit(5), "{time:?}");
}

/// Each element made its own copy of the map of the registered properties, also when its siblings had the same map. The
/// copies went above the layout limit, and the page showed nothing.
#[test]
fn many_registered_properties_need_one_map() {
    let mut h = harness("<!DOCTYPE html><body></body>");
    eval(&mut h, "for (let s = 0; s < 3; s++) { let t = ''; for (let i = 0; i < 4000; i++) t += `@property --a${s}-${i} { syntax: '*'; inherits: false; initial-value: 1 }`; document.head.append(Object.assign(document.createElement('style'), { textContent: t })); } 0");
    eval(&mut h, "document.body.innerHTML = '<div style=\"--a1-1: 2\">' + '<p>x</p>'.repeat(5000) + '</div>'; 0");
    let start = Instant::now();
    h.settle();
    assert!(start.elapsed() < limit(4), "{:?}", start.elapsed());
    assert_eq!(eval(&mut h, "['div', 'p'].map((s) => getComputedStyle(document.querySelector(s)).getPropertyValue('--a1-1')).join()"), "2,1");
    assert_ne!(eval(&mut h, "document.querySelector('p').getBoundingClientRect().height"), "0");
    assert!(h.page.layout_memory().1 < 64 << 20, "{:?}", h.page.layout_memory());
}

/// The parsers of CSS read the text of a script without steps, so a task had no end: one step for 64 bytes, or no step.
#[test]
fn the_text_of_css_counts_as_steps() {
    let big: String = (0..40_000).map(|i| format!("--b{i}:x;")).collect();
    for (css, setup, op) in [
        (format!("p {{ {big} }}"), "s = rules[0].style", "s.color = i % 2 ? 'red' : 'blue'"),
        (format!("p {{ {big} }}"), "s = rules[0].style", "s.getPropertyValue('color')"),
        (format!("p {{ {big} }}"), "s = rules[0].style", "s.length"),
        (format!("p {{ {big} }}"), "r = rules[0]", "r.cssText"),
        (format!("p {{ {big} a {{ color: red }} }}"), "s = rules[0].cssRules[0].style", "s.color = i % 2 ? 'red' : 'blue'"),
        (format!("@media screen {{ p {{ {big} }} }}"), "r = rules[0]", "r.cssRules[0].cssText"),
        (String::new(), "t = 'calc(' + '1px + '.repeat(80000) + '1px)'", "CSS.supports('width', t)"),
        (String::new(), "t = 'selector(' + 'a '.repeat(200000) + ')'", "CSS.supports(t)"),
        (String::new(), "t = ':is(' + 'a,'.repeat(200000) + 'b)'", "document.body.matches(t)"),
        (String::new(), "t = ':is(' + 'a,'.repeat(200000) + 'b)'", "document.querySelector(t)"),
        (String::new(), "t = '--x:' + 'a '.repeat(200000)", "document.body.style.cssText = t"),
        (String::new(), "t = '@counter-style x { system: cyclic; symbols: ' + 'a '.repeat(200000) + '}'", "sheet.insertRule(t); sheet.cssRules[0].name; sheet.deleteRule(0)"),
    ] {
        let (mut h, _) = styled(&css, "<p>x</p>");
        let before = h.page.dom().steps;
        eval(&mut h, &format!("var sheet = document.getElementById('st').sheet, rules = sheet.cssRules, {setup}; 0"));
        let start = h.page.dom().steps;
        let r = eval(&mut h, &format!("var n = 0; for (let i = 0; i < 10; i++) {{ {op}; n++ }} n"));
        assert_eq!(r, "10", "{op}");
        // The counter starts again with each task.
        let steps = h.page.dom().steps;
        let each = if steps > start { steps - start } else { steps } / 10;
        assert!(each > 10_000, "{op}: {each} steps ({before}, {start}, {steps})");
    }
}

/// Rule objects after the end of their sheet, their rule, and their document.
#[test]
fn a_rule_that_a_script_keeps() {
    let (mut h, _) = styled("@media all { p { color: red; a { color: red } } } p { color: green }", "<p><a>x</a></p><iframe></iframe>");
    let code = "var st = document.getElementById('st'), sheet = st.sheet, media = sheet.cssRules[0], p = media.cssRules[0], a = p.cssRules[0], text = () => [p, a, media].map((r) => `${r.parentRule === null}${r.parentStyleSheet === null}`).join();
      var log = [text()]; media.deleteRule(0); log.push(text()); p.style.color = 'blue'; p.insertRule('b{}'); p.selectorText = 'q'; a.style.color = 'blue'; a.selectorText = 'i'; log.push(p.cssText.replace(/\\s+/g, ' ')); log.push(media.cssRules.length);
      sheet.deleteRule(0); media.insertRule('p{color:blue}', 0); media.media.mediaText = 'print'; log.push(media.cssText.replace(/\\s+/g, ' '));
      st.textContent = 'p { color: red }'; sheet.insertRule('p { color: blue !important }', 0); log.push(st.sheet === sheet, st.sheet.cssRules.length); st.remove(); sheet.insertRule('p{}', 0); document.head.append(st); log.push(st.sheet === sheet); log.join('|')";
    assert_eq!(eval(&mut h, code), "falsefalse,falsefalse,truefalse|truetrue,falsetrue,truefalse|q { color: blue; & b { } & i { color: blue; } }|0|@media print { p { color: blue; } }|false|1|false");
    h.settle();
    assert_eq!(color(&mut h, "p"), RED);
    // The document of the rule goes away.
    let code = "var f = document.querySelector('iframe'), d = f.contentDocument; d.head.innerHTML = '<style>@container (width > 1px) { p { i {} } }</style>'; var s = d.querySelector('style').sheet, r = s.cssRules[0]; f.remove();
      var out = []; for (const op of [() => r.insertRule('a{}', 0), () => s.insertRule('a{}', 0), () => { r.cssRules[0].style.color = 'red'; }, () => { r.cssRules[0].selectorText = 'b'; }, () => s.deleteRule(0), () => r.cssText.length > 0]) { try { out.push(String(op())); } catch (e) { out.push(e.name); } } out.join()";
    assert_eq!(eval(&mut h, code), "0,0,TypeError,undefined,undefined,true");
    h.settle();
}

/// Numbers that are not finite, or that are very large, in each place that takes a length.
#[test]
fn hostile_numbers_in_the_layout() {
    let values = ["calc(1px / 0)", "calc(-1px / 0)", "calc(0px / 0)", "calc(NaN * 1px)", "calc(infinity * 1%)", "1e38%", "-1e38%", "calc(1e38% - 1e38px)", "calc(1e38% + 1e38px)", "3e38px", "1e39px", "pow(1e30, 5) * 1px", "calc(pow(1e30, 5) * 1px)", "hypot(1e30px, 1e30px)", "mod(5px, 0px)", "rem(infinity * 1px, 5px)", "round(up, 1px, infinity * 1px)", "calc(sign(0 / 0) * 1px)", "calc(tan(90deg) * 1px)", "calc(1px * exp(1000))", "clamp(1px, NaN * 1px, 5px)", "max(-infinity * 1px, -1e38%)", "calc(1cqw / 0)", "calc(1e38em)"];
    let props = ["width", "height", "min-width", "max-height", "margin", "padding", "font-size", "line-height", "text-indent", "left", "border-width", "flex-basis", "gap", "border-radius", "letter-spacing", "column-width", "grid-template-columns", "transform:translate", "--len", "background-size", "outline-width", "inset", "aspect-ratio"];
    let numbers = ["1e39", "-1e39", "calc(1 / 0)", "calc(0 / 0)", "3e38", "1e-45"];
    let number_props = ["line-height", "flex-grow", "flex-shrink", "flex: 1 1", "opacity", "scale", "zoom", "aspect-ratio", "order", "z-index", "tab-size", "font-size-adjust", "orphans", "column-count", "border-image-slice", "animation-iteration-count"];
    for outer in ["block", "flex", "grid"] {
        for (prop, values) in props.iter().map(|p| (*p, &values[..])).chain(number_props.iter().map(|p| (*p, &numbers[..]))) {
            let body: String = values.iter().map(|v| {
                let decl = match prop {
                    "transform:translate" => format!("transform: translate({v}, {v})"),
                    _ => format!("{prop}: {v}"),
                };
                format!("<section style='display:{outer};container-type:inline-size;position:relative'><div style='{decl};position:relative'>a b<b style='position:absolute;width:var(--len);inset:1px'>x</b><i style='width:50%;display:inline-block'>y</i></div><p>z</p></section>")
            }).collect();
            let css = "@property --len { syntax: '<length-percentage>'; inherits: true; initial-value: 0px } @container (width > 100px) { i { padding: 1cqw } }";
            let (mut h, time) = styled(css, &body);
            assert!(time < limit(5), "{outer} {prop}: {time:?}");
            let bad = eval(&mut h, "[...document.querySelectorAll('*')].filter((e) => { const r = e.getBoundingClientRect(); return [r.x, r.y, r.width, r.height, e.scrollWidth, e.scrollHeight].some(Number.isNaN); }).map((e) => e.outerHTML + JSON.stringify(e.getBoundingClientRect()) + e.scrollWidth + ' ' + e.scrollHeight + e.parentNode.innerHTML).slice(0, 3).join('\\n')");
            assert_eq!(bad, "", "{outer} {prop}");
            h.page.display_list();
        }
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn of<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

const RULES: &[&str] = &[
    "dialog, [popover] { transition: all 1s allow-discrete; overlay: none }", "::backdrop { transition: overlay 1s allow-discrete; overlay: auto }", ".a { display: flex; flex-flow: row-reverse wrap; reading-flow: flex-visual; reading-order: 2 }",
    ".b { display: grid; reading-flow: grid-columns; border-spacing: var(--x) 1px }", "p { -webkit-user-modify: read-write; caret-shape: block; caret-animation: manual; -webkit-transform-origin-x: var(--x) }",
    "@function --f(--a) { --l: calc(var(--a) * 2); result: var(--l); @media (width > 400px) { result: attr(data-x px, 3px) } }",
    ".a { width: --f(4px); margin-left: calc(sibling-index() * 1px); --y: sibling-count() }", "p { padding: attr(data-x px); min-height: calc-size(min-content, size + 2px); --x: attr(data-x type(<length>)) }",
    ".b { height: if(style(--y: 4): attr(data-x px, 9px); media(width > 400px): 8px; else: --f(var(--x))) }", ".c { margin-top: random(--k element-scoped, 0px, 9px); &::before { content: attr(data-x) } }",
    ".a { offset-path: circle(var(--x)) content-box; offset-distance: 30%; offset-position: 10% 1cqw }", ".b { offset-path: ray(30deg sides contain at right 10px top); overflow: auto }", "p { border-radius: 8px; corner-shape: scoop superellipse(var(--y)); border-shape: circle(var(--x)) inset(1cqw) }",
    ".d { float: left; shape-outside: linear-gradient(to right, var(--z), transparent); shape-image-threshold: calc(var(--y) / 9); object-view-box: inset(var(--x)); corner-top-shape: bevel }",
    ".a { columns: 2 / var(--x); gap: var(--x); rule: repeat(auto, var(--x) solid var(--z), 2px dotted); rule-inset: overlap-join / 1cqw; column-wrap: wrap }", "p { -webkit-box-reflect: below var(--x) linear-gradient(var(--z), transparent); margin-trim: block-start }",
    ".b { display: grid; gap: 4px; rule: 1px solid, repeat(2, 3px dashed var(--z)); rule-break: intersection; rule-visibility-items: around }", ".d { -webkit-mask-box-image: linear-gradient(var(--z), transparent) 3 / var(--x); column-height: calc(var(--y) * 5px) }",
    ".c::first-letter { initial-letter: calc(var(--y) / 2) 2; padding: var(--x) }", "p { text-autospace: normal; ruby-overhang: none; text-decoration: underline; text-decoration-inset: var(--x) 10%; baseline-source: last }",
    "@font-feature-values serif2 { @styleset { a: 1 } }", ".a { font-family: serif2; font-variant-alternates: styleset(a) historical-forms }",
    "@media all { .c { overflow: auto; max-height: 20px } .c::-webkit-scrollbar { width: 6px; height: 4px } .c::-webkit-scrollbar-thumb:hover { color: var(--z) } }",
    "@media all { ::-webkit-scrollbar { width: var(--x) } .b { overflow: scroll; scrollbar-gutter: stable both-edges } }", "::details-content { color: var(--z); content-visibility: visible; padding: 2px }",
    "@media all { .a::details-content { display: contents } [open]::details-content { display: flex; --y: 6 } }",
    "@container (width > 200px) { .a { color: red } p { padding: 1cqw } }", "@container n (width < 300px) { .b { --x: 3px } }", "@container style(--x: 2px) { .c { color: blue; .a { --y: 4 } } }",
    "@container style(--y > 3) { * { outline: 1px solid } }", "@container not style(--x) { .b { width: 50% } }", "@container (orientation: portrait) or (height > 40px) { .c::before { content: 'q'; width: 2cqh } }",
    "@property --x { syntax: '<length>'; inherits: false; initial-value: 1px }", "@property --y { syntax: '<number>'; inherits: true; initial-value: 2 }", "@property --x { syntax: '*'; inherits: true }", "@property --z { syntax: '<color>'; inherits: true; initial-value: green }",
    "@scope (.a) to (.b) { p { color: green } :scope { --x: 5px } & > .c { margin: 1px } }", "@scope (.c) { .a { --y: var(--x) } @scope (.b) to (:scope > .d) { * { color: var(--z) } } }", "@scope { .d { width: 30px } }", "@scope (dialog, [popover]) { p { --z: red } }",
    ".a { & .b { color: teal } &:has(.c) { padding: 2px } .d & { --x: 2px } &.c { --y: 7 } @media (width > 400px) { height: 30px } }", ".b, .c { :is(.d, &) > p { color: navy } + & { --x: 7px } &:not(.a) { container-type: normal } }", "p { width: var(--x); --x: 2px; line-height: calc(var(--y, 1) * 10px) }",
    ":open { --x: 2px; .a { color: olive } }", ":popover-open { --y: 5 } ", "dialog:modal { container: n / size; width: 250px; height: 90px } ", "::backdrop { color: var(--z); width: var(--x) }", "::file-selector-button { color: light-dark(red, blue); padding: var(--x); width: calc(1cqw + 1px) }", "input { --x: 2px; .a & { --x: 9px } @container (width > 100px) { &::file-selector-button { margin: 3px } } }",
    ".d { color-scheme: dark; color: light-dark(var(--z), yellow) }", ":host { container-type: inline-size; --x: 2px }", ":host(.a) p { color: red }", "::slotted(.b) { --y: 9; color: light-dark(red, blue) }", ":host-context(.c) { --x: 4px }", "@layer q { .a { --x: revert-layer } .b { --x: 9px !important } }", ".c { font-size: calc(var(--y) * 2px); container-name: n }", "section { container: n / inline-size }", ".b { container-type: size; height: 60px }", ".a:nth-child(2n of .b) { --x: 8px }",
    ".a { all: initial; .b { all: unset !important } }", "@layer one { .b { all: revert-layer } }", "@layer two { .b { color: red; all: revert } }", "@container (width > 200px) { .c { all: inherit } }",
    ".c { display: -webkit-box; -webkit-box-pack: justify; -webkit-box-align: last baseline; -webkit-box-orient: vertical; & > * { -webkit-box-flex: 2; place-self: last baseline safe end } }",
    ".b { display: inline; box-decoration-break: clone; padding: 2px; border: 1px solid; background: linear-gradient(red, var(--z)), red; background-blend-mode: multiply, screen }",
    ".d { offset: path('M 0 0 C 10 10 20 0 30 40 z') calc(var(--x) + 30%) auto 20deg / left 2px }", ".a { -webkit-text-security: disc; &::first-line { text-transform: uppercase } }",
    ".b { -webkit-text-stroke: var(--x) var(--z); &::first-letter { -webkit-text-stroke-width: 3px } }", ".c { align-items: last baseline; justify-content: unsafe center; display: grid; place-items: legacy center }",
];
const CLASSES: &[&str] = &["a", "b", "c", "d"];

/// Random changes of the tree, of the rules, and of the states: the incremental update gives the result of a full one.
#[test]
fn random_changes_give_the_result_of_a_full_update() {
    let seeds = std::env::var("CSS_REVIEW_SEEDS").ok().and_then(|s| s.parse().ok()).unwrap_or(40u64);
    let only = std::env::var("CSS_REVIEW_SEED").ok().and_then(|s| s.parse::<u64>().ok());
    for seed in only.map_or(1..seeds + 1, |s| s..s + 1) {
        let mut r = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut h = harness("<!DOCTYPE html><style id=st></style><body></body>");
        eval(&mut h, "var made = 0; const at = (root, i) => { const l = root.querySelectorAll('.n'); return l[i % l.length]; };
          const build = (root, depth) => { for (let i = 0; i < 3; i++) { const e = document.createElement(['section', 'div', 'p', 'dialog', 'input', 'div', 'details'][(made * 7 + i) % 7]); made++; e.className = 'n ' + 'abcd'[made % 4]; if (e.localName === 'input') e.type = 'file'; else e.append('t'); if (made % 5 === 0) e.popover = 'auto'; root.append(e); if (depth > 0 && e.localName !== 'input') { if (made % 4 === 1 && ['div', 'section', 'p'].includes(e.localName)) { const s = e.attachShadow({ mode: 'open' }); s.innerHTML = '<style></style><slot></slot>'; build(s, depth - 1); hosts.push(s); } build(e, depth - 1); } } };
          var hosts = [document], loose = document.createElement('p'); build(document.body, 2); var sheets = () => hosts.map((h) => h.querySelector('style')?.sheet).filter((s) => s); const node = (a, b) => at(hosts[a % hosts.length], b) ?? loose; 0");
        let mut log: Vec<String> = Vec::new();
        for _ in 0..40 {
            let (a, b, c, d) = (r.below(64), r.below(64), r.below(64), r.below(64));
            let (class, rule) = (r.of(CLASSES), r.of(RULES));
            let op = match r.below(17) {
                0..=3 => format!("sheets()[{a} % sheets().length].insertRule({rule:?}, 0)"),
                4 => format!("{{ const s = sheets()[{a} % sheets().length]; if (s.cssRules.length) s.deleteRule({b} % s.cssRules.length) }}"),
                5 | 6 => format!("node({a}, {b}).classList.toggle('{class}')"),
                7 => format!("node({a}, {b}).style.setProperty('--{}', '{}')", ["x", "y", "z"][c % 3], ["2px", "4", "red", "", "var(--y)", "1em"][d % 6]),
                8 => format!("{{ const e = node({a}, {b}); try {{ if (e.localName === 'details') e.open = !e.open; else if (e.localName === 'dialog') e.open ? e.close() : {c} % 2 ? e.showModal() : e.show(); else if (e.popover) e.togglePopover(); }} catch {{}} }}"),
                9 => format!("{{ const e = node({a}, {b}), t = node({c}, {d}); if (!e.contains(t) && !t.contains(e) && e.getRootNode() === t.getRootNode()) t.after(e); }}"),
                10 => format!("{{ const e = node({a}, {b}); e.style.colorScheme = ['dark', 'light', ''][{c} % 3]; }}"),
                11 => format!("{{ const e = node({a}, {b}); e.style.containerType = ['size', 'inline-size', 'normal', ''][{c} % 4]; e.style.width = ['', '150px', '350px', '10cqw'][{d} % 4]; }}"),
                12 => format!("{{ const s = sheets()[{a} % sheets().length], g = [...s.cssRules].filter((x) => x.cssRules); if (g.length) {{ const x = g[{b} % g.length]; if ({c} % 3 === 0 && x.cssRules.length) x.deleteRule(0); else if (x.selectorText && {c} % 3 === 1) x.selectorText = '.{class}, p'; else try {{ x.insertRule('.{class} {{ --x: 3px; color: var(--z) }}', 0) }} catch {{}} }} }}"),
                13 => format!("node({a}, {b}).remove()"),
                15 => format!("{{ const e = node({a}, {b}); {c} % 4 ? e.setAttribute('data-x', ['2', '11', 'var(--x)'][{c} % 4 - 1]) : e.removeAttribute('data-x'); }}"),
                14 => format!("{{ const e = node({a}, {b}); if (e.localName === 'div' && !e.shadowRoot) {{ try {{ const s = e.attachShadow({{ mode: 'open' }}); s.innerHTML = '<style></style><p class=\"n {class}\">s<slot></slot></p>'; hosts.push(s); }} catch {{}} }} }}"),
                _ => {
                    h.page.set_viewport(gloria::page::Viewport { width: [500.0, 300.0, 800.0][a % 3], height: [400.0, 700.0][b % 2], device_pixel_ratio: 1.0 });
                    "0".to_string()
                }
            };
            log.push(op.clone());
            eval(&mut h, &format!("{op}; 0"));
            if r.below(3) > 0 {
                h.page.pump();
            }
            if let Err(e) = h.page.check_incremental() {
                panic!("seed {seed}, operation {}: {e}\n{}", log.len(), log.join("\n"));
            }
        }
    }
}

/// Only the parse of the selectors counted as steps. A call that matches a long list with many elements, or that walks
/// over the tree again for each element, ran for minutes in one step.
#[test]
fn the_work_of_a_selector_counts() {
    for (what, call) in [
        ("a long list", "document.querySelectorAll(Array.from({length: 60000}, (_, i) => ':not(i, b' + i + ') > u').join())"),
        ("a list in :is", "document.querySelectorAll(':is(' + Array.from({length: 60000}, (_, i) => '[a' + i + ']').join() + ')')"),
        ("a walk", "document.querySelectorAll('p:has(~ u), p:has(~ p ~ b), p:has(~ i)')"),
        ("the first", "document.querySelector(':is(p ~ p ~ p ~ p) ~ :has(~ u)')"),
        ("closest", "const s = Array.from({length: 60000}, (_, i) => '[a' + i + '] i').join(); for (;;) document.querySelector('p').closest(s)"),
        ("matches", "const s = Array.from({length: 60000}, (_, i) => '[a' + i + '] i').join(); for (;;) document.querySelector('p').matches(s)"),
    ] {
        let (mut h, _) = styled("", &"<p>x</p>".repeat(20_000));
        let start = Instant::now();
        let out = h.page.eval(&format!("{{ {call}; }} 'done'"));
        let time = start.elapsed();
        assert!(out.is_err(), "{what}");
        assert!(time < limit(60), "{what}: {time:?} {out:?}");
        assert_eq!(eval(&mut h, "document.querySelectorAll('p + p').length + ' ' + document.querySelector('body > p').matches(':first-child')"), "19999 true", "{what}");
    }
}
