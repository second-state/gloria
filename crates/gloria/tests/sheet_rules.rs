//! `insertRule`, `deleteRule`, and the rules of a sheet with many rules: the libraries that write CSS from scripts add
//! each rule with one call. The work of a call must not grow with the number of rules of the sheet.

mod common;

use common::{harness, Harness, PLAIN};

const PAGE: &str = "<style id=s></style><p id=p class=c9>x</p><div id=host></div>
<script>
const made = new CSSStyleSheet();
document.adoptedStyleSheets = [made];
host.attachShadow({ mode: 'open' }).innerHTML = '<p>y</p>';
host.shadowRoot.adoptedStyleSheets = [made];
</script>";

fn page() -> Harness {
    harness(&format!("<!doctype html>{PLAIN}{PAGE}"))
}

fn js(h: &mut Harness, code: &str) -> String {
    h.page.eval(code).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// The units of work of a script and of the frame after it.
fn work(code: &str) -> u64 {
    let mut h = page();
    // The steps of 10000 calls. With a copy of all rules for each call, they were more than 400 million.
    h.page.set_step_budget(40_000_000);
    let before = gloria::work::items_done();
    js(&mut h, code);
    h.page.pump();
    gloria::work::items_done() - before
}

#[test]
fn the_work_of_a_new_rule_does_not_grow_with_the_sheet() {
    for code in [
        "for (let i = 0; i < N; i++) s.sheet.insertRule(`.c${i} { width: ${i}px }`, s.sheet.cssRules.length)",
        "for (let i = 0; i < N; i++) s.sheet.insertRule(`.c${i} { width: ${i}px }`)",
        "for (let i = 0; i < N; i++) made.insertRule(`.c${i} { width: ${i}px }`, i >> 1)",
        "for (let i = 0; i < N; i++) { s.sheet.insertRule('a { top: 0 }'); if (i % 2) s.sheet.deleteRule(i >> 2); }",
        "for (let i = 0; i < N; i++) s.sheet.insertRule(`.c${i} { width: 1px }`, i); for (const r of s.sheet.cssRules) r.style.width = '2px'",
    ] {
        let (small, large) = (work(&code.replace('N', "1000")), work(&code.replace('N', "10000")));
        assert!(small >= 1000, "{code}: the counter counts");
        assert!(large <= small * 11, "{code}: {small} {large}");
    }
}

#[test]
fn the_rules_of_a_changed_sheet_have_their_order() {
    let mut h = page();
    let texts = "[...s.sheet.cssRules].map((r) => r.selectorText).join()";
    js(&mut h, "const t = s.sheet; t.insertRule('a {}'); t.insertRule('b {}', 0); t.insertRule('c {}', 2); t.insertRule('d {}', 1); t.deleteRule(2)");
    assert_eq!(js(&mut h, texts), "b,d,c");
    js(&mut h, "t.insertRule('p { width: 10px }', 3); t.insertRule('p { width: 20px }', 3)");
    assert_eq!(js(&mut h, "getComputedStyle(p).width"), "10px");
    js(&mut h, "t.deleteRule(4)");
    assert_eq!(js(&mut h, "getComputedStyle(p).width"), "20px");
    // The style object of a rule, and the rule after the script removed it.
    js(&mut h, "var r = t.cssRules[3]; r.style.width = '30px'");
    assert_eq!(js(&mut h, "getComputedStyle(p).width"), "30px");
    js(&mut h, "t.deleteRule(3); r.style.width = '40px'; r.selectorText = '*'");
    assert_eq!(js(&mut h, "getComputedStyle(p).width + ' ' + r.cssText + ' ' + t.cssRules.length"), format!("{} * {{ width: 40px; }} 3", js(&mut h, "innerWidth + 'px'")));
    // `disabled`, and the sheet after it.
    js(&mut h, "t.insertRule('p { width: 7px }', 3); t.disabled = true");
    assert_ne!(js(&mut h, "getComputedStyle(p).width"), "7px");
    js(&mut h, "t.insertRule('p { width: 8px }', 4); t.disabled = false");
    assert_eq!(js(&mut h, "getComputedStyle(p).width"), "8px");
    // A new text of the element makes a new sheet. The old one changes nothing.
    js(&mut h, "s.textContent = 'p { width: 9px }'; t.insertRule('p { width: 1px }', 0)");
    assert_eq!(js(&mut h, "getComputedStyle(p).width + ' ' + (s.sheet === t) + ' ' + s.sheet.cssRules.length"), "9px false 1");
}

#[test]
fn each_root_that_adopts_a_sheet_sees_a_change() {
    let mut h = page();
    let read = "[p, host.shadowRoot.firstChild].map((e) => getComputedStyle(e).width).join()";
    js(&mut h, "made.insertRule('p { width: 10px }')");
    assert_eq!(js(&mut h, read), "10px,10px");
    js(&mut h, "made.cssRules[0].style.width = '11px'");
    assert_eq!(js(&mut h, read), "11px,11px");
    js(&mut h, "made.replaceSync('p { width: 12px } @media all { p { width: 13px } }')");
    assert_eq!(js(&mut h, read), "13px,13px");
    js(&mut h, "made.deleteRule(1); made.insertRule('p { width: 14px }', 1); document.adoptedStyleSheets = []; made.insertRule('p { width: 15px }', 2)");
    let full = js(&mut h, "innerWidth + 'px'");
    assert_eq!(js(&mut h, read), format!("{full},15px"));
    js(&mut h, "document.adoptedStyleSheets.push(made)");
    assert_eq!(js(&mut h, read), "15px,15px");
}

/// A script cannot change the list of `cssRules`: it is a `CSSRuleList`.
#[test]
fn attack_a_script_changes_the_list_of_the_rules() {
    let mut h = page();
    js(&mut h, "var t = s.sheet; t.insertRule('p { width: 10px }'); t.insertRule('a {}', 1);");
    for code in ["Array.prototype.shift.call(t.cssRules)", "'use strict'; t.cssRules[0] = t.cssRules[1]", "Object.defineProperty(t.cssRules, 0, { value: 1 })", "'use strict'; t.cssRules.length = 0"] {
        assert!(h.page.eval(code).is_err(), "{code}");
    }
    let _ = h.page.eval("Object.freeze(t.cssRules)");
    js(&mut h, "t.insertRule('b {}', 0); t.deleteRule(2);");
    assert_eq!(js(&mut h, "[...t.cssRules].map((r) => r.selectorText).join() + ' ' + t.cssRules.length + getComputedStyle(p).width"), "b,p 210px");
}

/// The sheet of an `@import` rule (`CSSImportRule.styleSheet`): its changes stay when the sheet around it changes.
#[test]
fn a_change_of_an_imported_sheet_stays() {
    let mut h = page();
    js(&mut h, "s.textContent = '@layer x; @import \"data:text/css,@import url(data:text/css,p%7Bwidth:1px%7D);p%7Bheight:1px%7D\"; b {}'; var t = s.sheet; var im = t.cssRules[1].styleSheet; var deep = im.cssRules[0].styleSheet;");
    let size = "getComputedStyle(p).width + ' ' + getComputedStyle(p).height";
    assert_eq!(js(&mut h, size), "1px 1px");
    js(&mut h, "deep.insertRule('p { width: 2px }', 1)");
    assert_eq!(js(&mut h, size), "2px 1px");
    js(&mut h, "im.cssRules[1].style.height = '3px'");
    assert_eq!(js(&mut h, size), "2px 3px");
    js(&mut h, "t.insertRule('i {}', 3)");
    assert_eq!(js(&mut h, size), "2px 3px");
    assert!(h.page.check_incremental().is_ok());
    js(&mut h, "t.media = 'print'");
    assert_ne!(js(&mut h, size), "2px 3px");
    js(&mut h, "t.media = ''; im.disabled = true");
    assert_ne!(js(&mut h, "getComputedStyle(p).height"), "3px");
    js(&mut h, "im.disabled = false; t.deleteRule(1); im.insertRule('p { height: 9px }', 2)");
    assert_ne!(js(&mut h, "getComputedStyle(p).height"), "9px", "the rule is not in the sheet");
    assert_eq!(js(&mut h, "im.parentStyleSheet + ' ' + (im.ownerRule instanceof CSSImportRule) + ' ' + deep.cssRules.length"), "null true 2");
}

/// The slots of the imported sheets go back when a script changes a sheet again and again.
#[test]
fn a_changed_import_does_not_make_the_page_grow() {
    let mut h = page();
    js(&mut h, "s.textContent = '@import \"data:text/css,p{width:1px}\"; b {}'; var im = s.sheet.cssRules[0].styleSheet;");
    let before = gloria::work::items_done();
    js(&mut h, "for (let i = 0; i < 200; i++) { im.insertRule(`p { width: ${i}px }`, 1); im.deleteRule(1); s.sheet.insertRule('u {}', 1); getComputedStyle(p).width; }");
    assert!(gloria::work::items_done() - before < 2_000_000);
    assert_eq!(js(&mut h, "getComputedStyle(p).width"), "1px");
}
