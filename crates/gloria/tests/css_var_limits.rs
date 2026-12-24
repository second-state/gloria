//! The limits of `var()` (docs/browser-design.md, section 5, "The limits of `var()`"): a style sheet that is not trusted
//! cannot use much memory or much time with custom properties. The tests read the counters of the memory and of the
//! work, not a clock. The values of the tables come from Chrome 159.

mod common;

use common::{harness, Harness};
use gloria::css::vars::MAX_VALUE_BYTES;
use gloria::navigate::PageEvent;
use gloria::work::items_done;

const MIB: u64 = 1 << 20;

fn eval(h: &mut Harness, js: &str) -> String {
    h.page.eval(js).unwrap_or_else(|e| panic!("{js}: {e}"))
}

fn page(css: &str, body: &str) -> Harness {
    harness(&format!("<!DOCTYPE html><style id=st>{css}</style><body>{body}</body>"))
}

/// `--a1` has two references to `--a0`, `--a2` has two references to `--a1`, and so on.
fn doubling(first: &str, levels: usize) -> String {
    let mut css = format!("--a0:{first};");
    for i in 1..=levels {
        css.push_str(&format!("--a{i}:var(--a{0}) var(--a{0});", i - 1));
    }
    css
}

/// The length of the value of a custom property of the first `div`.
fn length(h: &mut Harness, name: &str) -> String {
    eval(h, &format!("getComputedStyle(document.querySelector('div')).getPropertyValue('{name}').length"))
}

fn out_of_memory(h: &mut Harness) -> bool {
    h.page.take_events().iter().any(|e| matches!(e, PageEvent::OutOfMemory { .. }))
}

#[test]
fn a_value_that_doubles_ends_at_the_limit_of_one_value() {
    let before = items_done();
    let mut h = page(&format!("div{{{}width:var(--a60,7px);height:var(--a30)}}", doubling("x", 60)), "<div>x</div>");
    for (name, len) in [("--a10", 2047), ("--a15", 65535), ("--a20", MAX_VALUE_BYTES - 1), ("--a21", 0), ("--a60", 0)] {
        assert_eq!(length(&mut h, name), len.to_string(), "{name}");
    }
    // A value above the limit has no value: the fallback of a reference to it runs.
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('div')).width"), "7px");
    let work = items_done() - before;
    assert!(work < 20 * MIB, "{work}");
    let (_, peak) = h.page.layout_memory();
    assert!(peak < 10 << 20, "{peak}");
    assert!(!out_of_memory(&mut h));
}

#[test]
fn a_declared_value_has_the_same_limit() {
    for (len, wanted) in [(MAX_VALUE_BYTES, MAX_VALUE_BYTES), (MAX_VALUE_BYTES + 1, 1)] {
        let mut h = page("", "<div></div>");
        eval(&mut h, &format!("document.getElementById('st').textContent = 'div{{--a:1;--a:' + 'x'.repeat({len}) + '}}'; 0"));
        assert_eq!(length(&mut h, "--a"), wanted.to_string(), "{len}");
    }
}

/// An empty value makes no text, so only the number of the substitutions shows the work.
#[test]
fn the_number_of_paths_does_not_matter() {
    for first in ["", "1px"] {
        let before = items_done();
        let css = format!("div{{--a0:{first};{}width:var(--a300,9px)}}", (1..=300).map(|i| format!("--a{i}:var(--a{0},var(--a{0},var(--a{0})));", i - 1)).collect::<String>());
        let mut h = page(&css, "<div></div>");
        assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('div')).getPropertyValue('--a300')"), first);
        let work = items_done() - before;
        assert!(work < 100_000, "{work}");
    }
}

#[test]
fn a_long_chain_has_a_value() {
    let chain: String = (1..=3000).map(|i| format!("--a{i}:var(--a{});", i - 1)).collect();
    let mut h = page(&format!("div{{--a0:5px;{chain}width:var(--a3000)}}"), "<div></div>");
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('div')).width"), "5px");
}

/// The declarations, and the value of `--a`, `--b`, and `--c`.
const CYCLES: &[(&str, &str)] = &[
    ("--a:var(--b,1);--b:var(--a)", "||"),
    ("--a:var(--b,1);--b:var(--a,2)", "||"),
    ("--c:var(--a,9);--a:var(--b,1);--b:var(--a)", "||9"),
    ("--a:var(--a,3)", "||"),
    // The fallback that does not run makes no cycle.
    ("--c:1;--a:var(--c,var(--a))", "1||1"),
    ("--a:var(--c,var(--a))", "||"),
    ("--a:var(--b,var(--c));--b:1;--c:var(--a)", "1|1|1"),
    ("--a:var(--b,var(--c));--b:var(--a);--c:var(--a,5)", "||5"),
    // Each property of a cycle has no value, in each order of the declarations.
    ("--a:var(--b) var(--c,1);--b:var(--a);--c:var(--a,5)", "||"),
    ("--c:var(--a,5);--b:var(--a);--a:var(--b) var(--c,1)", "||"),
    ("--b:var(--a);--a:var(--b) var(--c,1);--c:var(--a,5)", "||"),
    ("--a:var(--n) var(--c);--c:var(--a,5)", "||"),
    // A reference with bad syntax drops the declaration.
    ("--a:5;--a:var();--b:6;--b:var(--a b);--c:7;--c:env(x y)", "5|6|7"),
    ("--a:x;--b:var(--a)px;--c:[var(--n, 3 )]", "x|x/**/px|[3]"),
];

#[test]
fn cycles_and_bad_references() {
    for (css, wanted) in CYCLES {
        let mut h = page(&format!("div{{{css}}}"), "<div></div>");
        let got = eval(&mut h, "const s = getComputedStyle(document.querySelector('div')); ['--a', '--b', '--c'].map(n => s.getPropertyValue(n)).join('|')");
        assert_eq!(got, *wanted, "{css}");
    }
}

/// Each element makes values of 1 MiB. The meter counts them, also the ones that no style keeps.
#[test]
fn many_large_values_are_in_the_layout_limit() {
    let props: String = (0..40).map(|i| format!("--b{i}:{i} var(--a19);")).collect();
    let mut h = page("", "");
    h.page.set_layout_limit(16 << 20);
    eval(&mut h, &format!("document.getElementById('st').textContent = ':root{{{}}} p{{{props}}}'; document.body.innerHTML = '<p>x</p>'.repeat(50); 0", doubling("x", 19)));
    let before = items_done();
    h.settle();
    assert!(out_of_memory(&mut h));
    let work = items_done() - before;
    assert!(work < 64 * MIB, "{work}");
    let (held, peak) = h.page.layout_memory();
    assert!(held <= peak && peak <= 16 << 20, "{held} {peak}");
}

/// The elements share a large value: the meter counts it approximately one time.
#[test]
fn the_elements_share_the_texts() {
    let mut h = page("", "");
    eval(&mut h, "document.getElementById('st').textContent = ':root{--big:' + 'x'.repeat(1 << 20) + '} p{--own:1; --same:var(--big)}'; document.body.innerHTML = '<p>x</p>'.repeat(2000); 0");
    let before = items_done();
    h.settle();
    assert!(!out_of_memory(&mut h));
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('p')).getPropertyValue('--same').length"), (1 << 20).to_string());
    let (held, _) = h.page.layout_memory();
    assert!(held < 64 << 20, "{held}");
    let work = items_done() - before;
    assert!(work < MIB, "{work}");
}

/// Declarations that make large texts and keep nothing: the work of one pass has a limit, and small values always work.
#[test]
fn the_work_of_one_pass_has_a_limit() {
    let uses = "width:var(--a20);height:var(--a20);color:var(--a20);margin:var(--a20);font:var(--a20)";
    let large = format!(":root{{{}--s:5px;--n:3}}", doubling("x", 20));
    for rule in [
        format!("p{{{uses}}}"),
        "p{--c:var(--a12) 1;width:var(--c)}".to_string(),
        // The fallbacks of `env()`.
        "p{width:env(none,var(--a20));height:env(none,var(--a20)) 1}".to_string(),
        // Registered properties.
        "@property --r{syntax:'*';inherits:false} @property --i{syntax:'<custom-ident>+';inherits:false;initial-value:a} p{--r:var(--a12) 1;--i:var(--a13)}".to_string(),
        // The keyframes.
        format!("@keyframes k{{0%{{{uses}}}100%{{--z:var(--a20);{uses}}}}} p{{animation:k 9s}}"),
        // The conditions with `style()`.
        "@container style(--q: var(--a20) 1) or style(var(--a20) > 2) or (not style(--a20: var(--a19) var(--a19))){p{color:red}} p{--w:1}".to_string(),
    ] {
        let mut h = page("", "");
        eval(&mut h, &format!("document.getElementById('st').textContent = \"{large} {rule} p{{padding-left:var(--s)}} @container style(--n: 3){{p{{padding-right:4px}}}}\"; document.body.innerHTML = '<p>x</p>'.repeat(3000); 0"));
        let before = items_done();
        h.settle();
        let work = items_done() - before;
        // A pass makes the styles a second time for the containers and the animations.
        assert!(work < 1100 * MIB, "{rule}: {}", work / MIB);
        assert!(!out_of_memory(&mut h), "{rule}");
        let last = "getComputedStyle(document.body.lastElementChild)";
        assert_eq!(eval(&mut h, &format!("{last}.paddingLeft + {last}.paddingRight")), "5px4px", "{rule}");
    }
}

/// `element.style` and the text of a rule keep the references, and they have no work from them.
#[test]
fn the_style_objects_do_not_substitute() {
    let mut h = page(&format!(":root{{{}}}", doubling("x", 60)), "<div></div>");
    let before = items_done();
    let got = eval(&mut h, "const d = document.querySelector('div'); d.style.setProperty('--z', 'var(--a59) var(--a59)'); d.style.width = 'var(--a60)'; d.style.cssText + document.styleSheets[0].cssRules[0].style.getPropertyValue('--a60')");
    assert_eq!(got, "--z: var(--a59) var(--a59); width: var(--a60);var(--a59) var(--a59)");
    h.settle();
    assert_eq!(eval(&mut h, "getComputedStyle(document.querySelector('div')).getPropertyValue('--z')"), "");
    let work = items_done() - before;
    assert!(work < 64 * MIB, "{work}");
}

/// The animations hold the values of their keyframes. The script gives the animation to other elements in each step.
#[test]
fn the_values_of_the_keyframes_are_in_the_layout_budget() {
    let mut h = page("", "");
    h.page.set_layout_limit(32 << 20);
    eval(&mut h, &format!("document.getElementById('st').textContent = ':root{{{}}} @keyframes k{{0%{{--z:var(--a18) 1}}100%{{--z:var(--a18) 2}}}} .k{{animation:k 99s linear}}'; document.body.innerHTML = '<p>x</p>'.repeat(200); 0", doubling("x", 18)));
    h.settle();
    let mut counted = 0;
    for i in 0..20 {
        eval(&mut h, &format!("for (let i = 0; i < 10; i++) document.body.children[{i} * 10 + i].className = 'k'; 0"));
        h.settle();
        counted = counted.max(h.page.layout_memory().0);
        if i == 0 {
            assert_eq!(eval(&mut h, "getComputedStyle(document.body.firstElementChild).getPropertyValue('--z').length"), "524289");
            assert!(!out_of_memory(&mut h));
        }
    }
    // The values count until they do not fit, and then the page refuses the styles. The style of an element counts its
    // map of custom properties in full: the styles that the animator keeps take no part of it.
    let (_, peak) = h.page.layout_memory();
    assert!(counted > 16 << 20 && peak <= 44 << 20, "{counted} {peak}");
    assert!(out_of_memory(&mut h));
    // The bytes go back with the animations, and the page shows the document.
    eval(&mut h, "for (const p of document.body.children) p.className = ''; 0");
    h.settle();
    let (held, _) = h.page.layout_memory();
    assert!(held > 0 && held < 4 << 20, "{held}");
    assert_eq!(eval(&mut h, "document.body.firstElementChild.getBoundingClientRect().width > 0"), "true");
}
