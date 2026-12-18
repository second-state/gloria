//! The invalidation of `:has()` is selective: a change gives new styles only to the anchors that it can reach and
//! to the elements that the rest of the selector reaches from them (`css::invalidate`, "The anchors of `:has()`").
//!
//! Each test counts the styles that the cascade computes for a change (`gloria::work::styles`), reads the computed
//! style, and compares the page with an update from nothing (`Page::check_incremental`).

mod common;

use common::Harness;

/// Many elements that no `:has()` reaches. A full style pass computes more than 1000 styles.
fn filler() -> String {
    "<p>x <span>y</span></p>".repeat(500)
}

fn page(style: &str, body: &str) -> Harness {
    let mut h = common::harness(&format!("<!DOCTYPE html><style>{style}</style><main>{body}</main><div id=filler>{}</div>", filler()));
    if let Err(e) = h.page.check_incremental() {
        panic!("the load: {e}");
    }
    h
}

/// Runs a change, and returns the number of styles that the cascade computed for it.
fn change(h: &mut Harness, script: &str) -> u64 {
    h.settle();
    let before = gloria::work::styles();
    h.page.eval(&format!("{{ {script} }}")).unwrap();
    h.settle();
    let made = gloria::work::styles() - before;
    if let Err(e) = h.page.check_incremental() {
        panic!("after {script}: {e}");
    }
    made
}

fn color(h: &mut Harness, id: &str) -> String {
    h.page.eval(&format!("getComputedStyle(document.getElementById('{id}')).color")).unwrap()
}

const RED: &str = "rgb(255, 0, 0)";
const BLACK: &str = "rgb(0, 0, 0)";

/// The limit for a selective change: far less than a full pass.
const FEW: u64 = 30;

/// Asserts that a change gives few new styles, and that the element `id` has the color after it.
fn few(h: &mut Harness, script: &str, id: &str, want: &str) {
    let made = change(h, script);
    assert!(made < FEW, "{script}: {made} styles");
    assert_eq!(color(h, id), want, "{script}");
}

#[test]
fn a_class_in_the_argument_reaches_the_ancestors() {
    let mut h = page(".box:has(.mark) { color: red }", "<div class=box id=a><p><span id=s>s</span></p></div><div class=box id=b><p id=t>t</p></div>");
    few(&mut h, "document.getElementById('s').classList.add('mark')", "a", RED);
    assert_eq!(color(&mut h, "b"), BLACK);
    few(&mut h, "document.getElementById('s').classList.remove('mark')", "a", BLACK);
    // A class that no selector reads gives no new style.
    assert_eq!(change(&mut h, "document.getElementById('t').classList.add('other')"), 0);
}

#[test]
fn a_change_of_an_anchor_without_the_feature_gives_no_new_styles() {
    let mut h = page("div:has(.mark) { color: red } .on { color: blue }", "<div id=a><p id=p>p</p></div>");
    let made = change(&mut h, "document.getElementById('p').setAttribute('data-q', 'x')");
    assert_eq!(made, 0);
    let made = change(&mut h, "document.getElementById('p').classList.add('on')");
    assert!(made < FEW, "{made}");
}

#[test]
fn a_child_relation() {
    let mut h = page(".box:has(> .mark) { color: red }", "<div class=box id=a><p id=p><span id=s>s</span></p></div>");
    few(&mut h, "document.getElementById('s').classList.add('mark')", "a", BLACK);
    few(&mut h, "document.getElementById('p').classList.add('mark')", "a", RED);
    few(&mut h, "document.getElementById('p').classList.remove('mark')", "a", BLACK);
}

#[test]
fn an_anchor_that_is_not_the_subject_gives_new_styles_to_its_subtree() {
    let mut h = page(
        ".box:has(.mark) .c { color: red } .box:has(.mark) + .d { color: red }",
        "<div class=box id=a><p class=c id=c>c</p><p id=s>s</p></div><div class=d id=d>d</div><div class=box><p class=c id=e>e</p></div>",
    );
    few(&mut h, "document.getElementById('s').classList.add('mark')", "c", RED);
    assert_eq!(color(&mut h, "d"), RED);
    assert_eq!(color(&mut h, "e"), BLACK);
    few(&mut h, "document.getElementById('s').classList.remove('mark')", "c", BLACK);
    assert_eq!(color(&mut h, "d"), BLACK);
}

#[test]
fn sibling_relations() {
    let mut h = page(
        ".x:has(+ .mark) { color: red } .y:has(~ .mark) { color: red } .z:has(~ div .mark) { color: red }",
        "<section><p class=x id=x>x</p><p id=n>n</p><p class=y id=y>y</p><p>q</p><p id=m>m</p></section>
         <section><p class=z id=z>z</p><p>w</p><div><p><span id=deep>deep</span></p></div></section>",
    );
    few(&mut h, "document.getElementById('n').classList.add('mark')", "x", RED);
    assert_eq!(color(&mut h, "y"), BLACK);
    few(&mut h, "document.getElementById('m').classList.add('mark')", "y", RED);
    few(&mut h, "document.getElementById('n').classList.remove('mark')", "x", BLACK);
    few(&mut h, "document.getElementById('deep').classList.add('mark')", "z", RED);
    few(&mut h, "document.getElementById('deep').classList.remove('mark')", "z", BLACK);
}

#[test]
fn an_insertion_and_a_removal() {
    let mut h = page(
        ".box:has(.mark) { color: red } .x:has(+ .mark) { color: red } .y:has(~ .mark) { color: red }",
        "<div class=box id=a><p id=p>p</p></div><section id=sec><p class=x id=x>x</p><p class=y id=y>y</p></section>",
    );
    few(&mut h, "const e = document.createElement('i'); e.className = 'mark'; e.id = 'new'; document.getElementById('p').append(e)", "a", RED);
    few(&mut h, "document.getElementById('new').remove()", "a", BLACK);
    few(&mut h, "const e = document.createElement('b'); e.className = 'mark'; e.id = 'm'; document.getElementById('sec').append(e)", "y", RED);
    assert_eq!(color(&mut h, "x"), BLACK);
    few(&mut h, "document.getElementById('y').after(document.getElementById('m'))", "x", BLACK);
    assert_eq!(color(&mut h, "y"), RED);
    few(&mut h, "document.getElementById('x').after(document.getElementById('m'))", "x", RED);
    few(&mut h, "document.getElementById('m').remove()", "x", BLACK);
    assert_eq!(color(&mut h, "y"), BLACK);
}

#[test]
fn attributes_and_ids() {
    let mut h = page(".box:has([data-on]) { color: red } .box:has(#here) { background: lime }", "<div class=box id=a><p id=p>p</p></div>");
    few(&mut h, "document.getElementById('p').setAttribute('data-on', '')", "a", RED);
    few(&mut h, "document.getElementById('p').removeAttribute('data-on')", "a", BLACK);
    let made = change(&mut h, "document.getElementById('p').id = 'here'");
    assert!(made < FEW, "{made}");
    assert_eq!(h.page.eval("getComputedStyle(document.getElementById('a')).backgroundColor").unwrap(), "rgb(0, 255, 0)");
}

#[test]
fn states() {
    let mut h = page(
        "li:has(input:checked) { color: red } form:has(:focus) { color: red }",
        "<ul><li id=li><input type=checkbox id=c></li></ul><form id=f><input id=i></form>",
    );
    few(&mut h, "document.getElementById('c').checked = true", "li", RED);
    few(&mut h, "document.getElementById('c').checked = false", "li", BLACK);
    few(&mut h, "document.getElementById('i').focus()", "f", RED);
    few(&mut h, "document.getElementById('i').blur()", "f", BLACK);
}

#[test]
fn structural_pseudo_classes_and_empty() {
    let mut h = page(
        "ul:has(> li:nth-child(3)) { color: red } .e:has(:empty) { color: red }",
        "<ul id=u><li>1</li><li>2</li></ul><div class=e id=e><p id=p>p</p></div>",
    );
    few(&mut h, "document.getElementById('u').append(document.createElement('li'))", "u", RED);
    few(&mut h, "document.getElementById('u').lastChild.remove()", "u", BLACK);
    few(&mut h, "document.getElementById('p').firstChild.data = ''", "e", RED);
    few(&mut h, "document.getElementById('p').firstChild.data = 'q'", "e", BLACK);
}

/// A complex selector in a selector list of the argument can read an element outside of the anchor.
#[test]
fn a_complex_selector_inside_the_argument() {
    let mut h = page(".box:has(:is(.out .in)) { color: red }", "<section id=o><div class=box id=a><p class=in>p</p></div></section>");
    change(&mut h, "document.getElementById('o').classList.add('out')");
    assert_eq!(color(&mut h, "a"), RED);
    change(&mut h, "document.getElementById('o').classList.remove('out')");
    assert_eq!(color(&mut h, "a"), BLACK);
}

/// The directionality of an element comes from its ancestors: a change outside of the anchor reaches it.
#[test]
fn the_directionality_inside_the_argument() {
    let mut h = page(".box:has(:dir(rtl)) { color: red }", "<section id=o><div class=box id=a><p>p</p></div></section>");
    change(&mut h, "document.getElementById('o').dir = 'rtl'");
    assert_eq!(color(&mut h, "a"), RED);
    change(&mut h, "document.getElementById('o').dir = 'ltr'");
    assert_eq!(color(&mut h, "a"), BLACK);
}

/// `:has()` in a nested rule: the parent rule is a list that the matcher reads for the nested rule.
#[test]
fn nested_rules() {
    let mut h = page(".box:has(.mark) { color: blue; & .c { color: red } }", "<div class=box id=a><p class=c id=c>c</p><p id=s>s</p></div>");
    few(&mut h, "document.getElementById('s').classList.add('mark')", "c", RED);
    few(&mut h, "document.getElementById('s').classList.remove('mark')", "c", BLACK);
}

/// `:has()` in a shadow tree, and `:host(:has())`.
#[test]
fn shadow_trees() {
    let mut h = page(
        "",
        "<div id=host></div><script>const r = document.getElementById('host').attachShadow({ mode: 'open' });
         r.innerHTML = '<style>:host(:has(.mark)) { color: red } div:has(.in) span { color: red }</style><div><span id=t>t</span><p id=p>p</p></div><slot></slot>';</script><p id=light>l</p>",
    );
    change(&mut h, "document.getElementById('host').shadowRoot.getElementById('p').classList.add('in')");
    assert_eq!(h.page.eval("getComputedStyle(document.getElementById('host').shadowRoot.getElementById('t')).color").unwrap(), RED);
    change(&mut h, "const p = document.createElement('p'); p.className = 'mark'; document.getElementById('host').append(p)");
    assert_eq!(color(&mut h, "host"), RED);
}

/// A change at the anchor itself can change the match of the argument below it.
#[test]
fn a_change_at_the_anchor_reaches_the_argument() {
    let mut h = page(".box:has(:dir(rtl)) { color: red } .k:has(:is(.out *)) { background: lime }", "<div class=box id=a><p>p</p></div><div class=k id=k><p>p</p></div>");
    change(&mut h, "document.getElementById('a').dir = 'rtl'");
    assert_eq!(color(&mut h, "a"), RED);
    change(&mut h, "document.getElementById('a').dir = 'ltr'");
    assert_eq!(color(&mut h, "a"), BLACK);
    change(&mut h, "document.getElementById('k').classList.add('out')");
    assert_eq!(h.page.eval("getComputedStyle(document.getElementById('k')).backgroundColor").unwrap(), "rgb(0, 255, 0)");
}
