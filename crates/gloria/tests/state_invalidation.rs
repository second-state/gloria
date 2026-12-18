//! The invalidation of the states of an element is selective (`css::invalidate`, "The spread of a state"):
//! a change of `:focus-within`, `:hover`, or `:focus` gives new styles to the elements whose state changed, and to the
//! descendants that a selector with the state at the left of a combinator can match. An insertion or a removal that
//! does not move the focus gives no new style for `:focus-within`.
//!
//! Each test counts the styles that the cascade computes for a change (`gloria::work::styles`), reads the computed
//! style, and compares the page with an update from nothing (`Page::check_incremental`).

mod common;

use common::Harness;
use gloria::page::InputEvent;

/// Many elements that no selector of the tests reaches. A full style pass computes more than 1000 styles.
fn filler() -> String {
    "<p>x <span>y</span></p>".repeat(500)
}

fn page(style: &str, body: &str) -> Harness {
    let mut h = common::harness(&format!("<!DOCTYPE html><style>body {{ margin: 0 }} {style}</style><main>{body}</main><div id=filler>{}</div>", filler()));
    if let Err(e) = h.page.check_incremental() {
        panic!("the load: {e}");
    }
    h
}

/// Runs a change, and returns the number of styles that the cascade computed for it.
fn change(h: &mut Harness, what: &str, run: impl FnOnce(&mut Harness)) -> u64 {
    h.settle();
    let before = gloria::work::styles();
    run(h);
    h.settle();
    let made = gloria::work::styles() - before;
    if let Err(e) = h.page.check_incremental() {
        panic!("after {what}: {e}");
    }
    made
}

fn script(h: &mut Harness, script: &str) -> u64 {
    change(h, script, |h| {
        h.page.eval(&format!("{{ {script} }}")).unwrap();
    })
}

/// Moves the pointer to the center of the element `id`.
fn hover(h: &mut Harness, id: &str) -> u64 {
    let at = h.page.eval(&format!("(function (r) {{ return (r.left + r.width / 2) + ',' + (r.top + r.height / 2); }})(document.getElementById('{id}').getBoundingClientRect())")).unwrap();
    let (x, y) = at.split_once(',').unwrap();
    let (x, y) = (x.parse().unwrap(), y.parse().unwrap());
    change(h, &format!("a pointer move to {id}"), |h| {
        h.page.handle_event(InputEvent::PointerMove { x, y });
    })
}

fn color(h: &mut Harness, id: &str) -> String {
    h.page.eval(&format!("getComputedStyle(document.getElementById('{id}')).color")).unwrap()
}

const RED: &str = "rgb(255, 0, 0)";
const BLACK: &str = "rgb(0, 0, 0)";

/// The limit for a selective change: far less than a full pass.
const FEW: u64 = 30;

fn few(h: &mut Harness, made: u64, what: &str) {
    assert!(made < FEW, "{what}: {made} styles");
    let _ = h;
}

#[test]
fn an_insertion_does_not_restyle_for_focus_within() {
    let mut h = page(
        "form:focus-within { color: red } .group:focus-within .label { color: red }",
        "<form id=f><div class=group id=g><b class=label id=l>l</b><input id=i></div></form><ul id=list><li>1</li><li>2</li></ul>",
    );
    let made = script(&mut h, "document.getElementById('list').append(document.createElement('li'))");
    few(&mut h, made, "an insertion without the focus");
    let made = script(&mut h, "document.getElementById('list').lastChild.remove()");
    few(&mut h, made, "a removal without the focus");
    let made = script(&mut h, "document.getElementById('i').focus()");
    few(&mut h, made, "the focus");
    assert_eq!(color(&mut h, "f"), RED);
    assert_eq!(color(&mut h, "l"), RED);
    // An insertion and a removal while an element has the focus.
    let made = script(&mut h, "document.getElementById('list').append(document.createElement('li'))");
    few(&mut h, made, "an insertion with the focus");
    let made = script(&mut h, "document.getElementById('g').append(document.createElement('i'))");
    few(&mut h, made, "an insertion next to the focus");
    // The removal of the focused element: its ancestors do not match `:focus-within` after it.
    let made = script(&mut h, "document.getElementById('i').remove()");
    few(&mut h, made, "the removal of the focused element");
    assert_eq!(color(&mut h, "f"), BLACK);
    assert_eq!(color(&mut h, "l"), BLACK);
}

#[test]
fn the_removal_of_an_ancestor_of_the_focus() {
    let mut h = page(
        "section:focus-within { color: red } .outer:focus-within > p { color: red }",
        "<section class=outer id=s><p id=p>p</p><div id=d><span><input id=i></span></div></section>",
    );
    script(&mut h, "document.getElementById('i').focus()");
    assert_eq!(color(&mut h, "s"), RED);
    assert_eq!(color(&mut h, "p"), RED);
    let made = script(&mut h, "document.getElementById('d').remove()");
    few(&mut h, made, "the removal of an ancestor of the focus");
    assert_eq!(color(&mut h, "s"), BLACK);
    assert_eq!(color(&mut h, "p"), BLACK);
    // The element comes back without the focus.
    let made = script(&mut h, "document.getElementById('s').append(document.getElementById('d'))");
    few(&mut h, made, "the insertion of the old subtree");
    assert_eq!(color(&mut h, "s"), BLACK);
}

#[test]
fn a_focus_move_restyles_the_descendants_that_the_selector_reaches() {
    let mut h = page(
        ".group:focus-within .label { color: red } div:focus-within > b { color: red }",
        "<div class=group id=g><b class=label id=l>l</b><input id=i></div><div id=other><b id=ob>b</b><input id=j></div>",
    );
    let made = script(&mut h, "document.getElementById('i').focus()");
    few(&mut h, made, "the focus");
    assert_eq!(color(&mut h, "l"), RED);
    assert_eq!(color(&mut h, "ob"), BLACK);
    let made = script(&mut h, "document.getElementById('j').focus()");
    few(&mut h, made, "a focus move");
    assert_eq!(color(&mut h, "l"), BLACK);
    assert_eq!(color(&mut h, "ob"), RED);
}

#[test]
fn hover_at_the_left_of_a_combinator() {
    let mut h = page(
        ".card:hover .title { color: red } h1:hover > a { color: red } .card:hover + .note { color: red } :hover > .x { text-decoration: underline }",
        "<div class=card id=c style='height:40px'><span class=title id=t>t</span></div><p class=note id=n>n</p>
         <h1 id=h><a id=a>a</a></h1><div id=plain style='height:40px'>plain</div>",
    );
    let made = hover(&mut h, "c");
    few(&mut h, made, "the hover of the card");
    assert_eq!(color(&mut h, "t"), RED);
    assert_eq!(color(&mut h, "n"), RED);
    let made = hover(&mut h, "h");
    few(&mut h, made, "the hover of the heading");
    assert_eq!(color(&mut h, "t"), BLACK);
    assert_eq!(color(&mut h, "a"), RED);
    let made = hover(&mut h, "plain");
    few(&mut h, made, "the hover of a plain element");
    assert_eq!(color(&mut h, "a"), BLACK);
}

#[test]
fn an_anchor_of_has_restyles_the_descendants_that_the_selector_reaches() {
    let mut h = page(
        "html:has(.flag) .target { color: red } body:has(.other) .target2 { color: red } .box:has(.flag) * { color: blue }",
        "<p class=target id=t>t</p><p class=target2 id=t2>t</p><div id=d>d</div><ul id=list><li>1</li></ul>",
    );
    let made = script(&mut h, "document.getElementById('d').classList.add('flag')");
    few(&mut h, made, "a class that an argument reads");
    assert_eq!(color(&mut h, "t"), RED);
    let made = script(&mut h, "document.getElementById('list').append(document.createElement('li'))");
    few(&mut h, made, "an insertion");
    let made = script(&mut h, "document.getElementById('d').classList.remove('flag')");
    few(&mut h, made, "the class goes");
    assert_eq!(color(&mut h, "t"), BLACK);
}

/// A control with a `form` attribute can belong to a form at another place, so a control that comes or goes changes
/// the validity of a form anywhere. An element without controls in it changes no form.
#[test]
fn an_insertion_without_controls_next_to_a_form_reference() {
    let mut h = page(
        "form:invalid { color: red }",
        "<form id=f></form><input form=f id=i><ul id=list><li>1</li></ul>",
    );
    let made = script(&mut h, "document.getElementById('list').append(document.createElement('li'))");
    few(&mut h, made, "an insertion without controls");
    assert_eq!(color(&mut h, "f"), BLACK);
    script(&mut h, "const e = document.createElement('input'); e.required = true; e.setAttribute('form', 'f'); document.getElementById('list').append(e)");
    assert_eq!(color(&mut h, "f"), RED);
}

/// An element with the id of a form before the form takes the controls of the form away.
#[test]
fn an_element_with_the_id_of_a_form() {
    let mut h = page("form:invalid { color: red }", "<div id=box></div><form id=f></form><input form=f required>");
    assert_eq!(color(&mut h, "f"), RED);
    script(&mut h, "const d = document.createElement('div'); d.id = 'f'; document.getElementById('box').append(d)");
    assert_eq!(h.page.eval("getComputedStyle(document.querySelector('form')).color").unwrap(), BLACK);
}

/// A removal without controls in a document with a `form` attribute does not compute all styles. The removal of a
/// control with a `form` attribute gives its form a new style.
#[test]
fn a_removal_without_controls_next_to_a_form_reference() {
    let mut h = page(
        "form:invalid { color: red }",
        "<form id=f></form><ul id=list><li class=item>1</li></ul><input form=f id=i required>",
    );
    assert_eq!(color(&mut h, "f"), RED);
    let made = script(&mut h, "document.querySelector('.item').remove()");
    few(&mut h, made, "a removal without controls");
    script(&mut h, "document.getElementById('i').remove()");
    assert_eq!(color(&mut h, "f"), BLACK);
}
