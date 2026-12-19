//! The invalidation of an insertion and a removal is selective (`css::invalidate`, "The runs of sibling combinators"
//! and "The form owners"): a child that comes or goes gives new styles only to the later siblings that a run of
//! sibling combinators reaches, and only to the controls and forms whose form owner or controls can change.
//!
//! Each test counts the styles that the cascade computes for a change (`gloria::work::styles`), reads the computed
//! style, and compares the page with an update from nothing (`Page::check_incremental`).

mod common;

use common::Harness;

/// Many elements that no selector of the tests reaches. A full style pass computes more than 1000 styles.
fn filler() -> String {
    "<p>x <span>y</span></p>".repeat(500)
}

/// A list of 200 items. The items 0, 100, and 199 have the ids `i0`, `i100`, and `i199`.
fn items(item: &str) -> String {
    (0..200).map(|i| if i % 100 == 0 || i == 199 { item.replacen("<li", &format!("<li id=i{i}"), 1) } else { item.to_string() }).collect()
}

fn page(style: &str, body: &str) -> Harness {
    let mut h = common::harness(&format!("<!DOCTYPE html><style>body {{ margin: 0 }} {style}</style><main>{body}</main><div id=filler>{}</div>", filler()));
    if let Err(e) = h.page.check_incremental() {
        panic!("the load: {e}");
    }
    h
}

/// Runs a script, and returns the number of styles that the cascade computed for it.
fn script(h: &mut Harness, script: &str) -> u64 {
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

fn color(h: &mut Harness, selector: &str) -> String {
    h.page.eval(&format!("getComputedStyle(document.querySelector('{selector}')).color")).unwrap()
}

const RED: &str = "rgb(255, 0, 0)";
const BLACK: &str = "rgb(0, 0, 0)";

/// The limit for a selective change: far less than a full pass.
const FEW: u64 = 30;

#[track_caller]
fn few(made: u64, what: &str) {
    assert!(made < FEW, "{what}: {made} styles");
}

/// Inserts an element with the class `a` before the item `at` (or at the end), and removes it again.
fn insert_and_remove(h: &mut Harness, at: Option<&str>, next: &str) {
    let place = at.map_or("null".to_string(), |id| format!("document.getElementById('{id}')"));
    let made = script(h, &format!("const e = document.createElement('li'); e.className = 'a'; e.id = 'new'; document.getElementById('list').insertBefore(e, {place})"));
    few(made, &format!("an insertion before {at:?}"));
    if !next.is_empty() {
        assert_eq!(color(h, next), RED, "after the insertion before {at:?}");
    }
    let made = script(h, "document.getElementById('new').remove()");
    few(made, &format!("a removal before {at:?}"));
    if !next.is_empty() {
        assert_eq!(color(h, next), BLACK, "after the removal before {at:?}");
    }
}

#[test]
fn an_adjacent_sibling_combinator_reaches_the_next_siblings() {
    let mut h = page(".a + li { color: red } .a + li + li + .b { font-size: 30px }", &format!("<ul id=list>{}</ul>", items("<li>x</li>")));
    insert_and_remove(&mut h, Some("i0"), "#i0");
    insert_and_remove(&mut h, Some("i100"), "#i100");
    insert_and_remove(&mut h, Some("i199"), "#i199");
    insert_and_remove(&mut h, None, "");
    // The removal of an item in the middle and at the start.
    let made = script(&mut h, "document.getElementById('i100').previousElementSibling.className = 'a'");
    few(made, "a class at the left of `+`");
    assert_eq!(color(&mut h, "#i100"), RED);
    let made = script(&mut h, "document.getElementById('i100').previousElementSibling.remove()");
    few(made, "the removal of the element at the left of `+`");
    assert_eq!(color(&mut h, "#i100"), BLACK);
    let made = script(&mut h, "document.getElementById('i0').remove()");
    few(made, "the removal of the first item");
}

#[test]
fn a_general_sibling_combinator_reaches_only_the_siblings_with_its_key() {
    let mut h = page(".a ~ .b { color: red }", &format!("<ul id=list>{}<li class=b id=last>b</li></ul>", items("<li>x</li>")));
    insert_and_remove(&mut h, Some("i0"), "#last");
    insert_and_remove(&mut h, Some("i199"), "#last");
    let made = script(&mut h, "document.getElementById('i100').className = 'a'");
    few(made, "a class at the left of `~`");
    assert_eq!(color(&mut h, "#last"), RED);
}

#[test]
fn a_sibling_combinator_with_a_descendant_combinator() {
    let mut h = page(".a + li span { color: red } .a ~ .b > i { color: red }", &format!("<ul id=list>{}<li class=b><i id=i>i</i></li></ul>", items("<li>x <span>s</span></li>")));
    insert_and_remove(&mut h, Some("i100"), "#i100 span");
    insert_and_remove(&mut h, Some("i0"), "#i");
}

/// A sibling combinator in a nested rule, in `:is()`, and in `:not()`.
#[test]
fn sibling_combinators_in_lists() {
    let mut h = page(
        ":is(.a + li) b { color: red } li:not(.a + li) > u { color: red } .a { & + li i { color: red } }",
        &format!("<ul id=list>{}</ul>", items("<li>x <b>b</b> <u>u</u> <i>i</i></li>")),
    );
    insert_and_remove(&mut h, Some("i100"), "#i100 b");
    insert_and_remove(&mut h, Some("i0"), "#i0 i");
    assert_eq!(color(&mut h, "#i0 u"), RED);
}

/// A run of sibling combinators in a list or in a parent rule, at the left of a sibling combinator: the run outside
/// of the list starts at the sibling that the run in the list reaches.
#[test]
fn a_sibling_run_in_a_list_continues_outside_of_the_list() {
    let body = format!("<ul id=list>{}<li id=p>p</li><li id=q>q</li><li id=r>r</li><li id=s>s</li>{}</ul>", items("<li>x</li>"), "<li>x</li>".repeat(100));
    let class = |h: &mut Harness, id: &str, name: &str, subject: &str, want: &str| {
        let made = script(h, &format!("document.getElementById('{id}').className = '{name}'"));
        few(made, &format!("the class {name:?} of {id}"));
        assert_eq!(color(h, subject), want, "the class {name:?} of {id}");
    };
    // A change of a class, without an insertion.
    let mut h = page(".a + li { & + li { color: red } }", &body);
    class(&mut h, "p", "a", "#r", RED);
    assert_eq!(color(&mut h, "#s"), BLACK);
    class(&mut h, "p", "", "#r", BLACK);

    let mut h = page(":is(.a + li) + li { color: red }", &body);
    insert_and_remove(&mut h, Some("p"), "#q");
    class(&mut h, "p", "a", "#r", RED);

    // The list is in the middle of the run outside, and a second list is in the first list.
    let mut h = page(".k + :not(:is(.a + li) + li) + li { color: red }", &body);
    assert_eq!(color(&mut h, "#s"), BLACK);
    class(&mut h, "q", "k", "#s", RED);
    class(&mut h, "p", "a", "#s", BLACK);
    class(&mut h, "p", "", "#s", RED);

    // A general sibling combinator in the list: the run reaches each later sibling with the key of the subject.
    let mut h = page(".a ~ .m { & + .t b { color: red } }", &body.replace("<li id=s>s</li>", "<li id=s class=t><b>s</b></li>"));
    class(&mut h, "r", "m", "#s b", BLACK);
    class(&mut h, "p", "a", "#s b", RED);
    class(&mut h, "p", "", "#s b", BLACK);
}

/// An item with a control in a document with a `form` attribute (the list of `discourse-login`).
#[test]
fn an_item_with_a_control_next_to_a_form_reference() {
    let mut h = page(
        "form:invalid { color: red } :invalid { outline: 1px solid red }",
        &format!("<form id=f></form><input form=f id=i required><ul id=list>{}</ul>", items("<li>x <button>b</button></li>")),
    );
    assert_eq!(color(&mut h, "#f"), RED);
    let made = script(&mut h, "const l = document.getElementById('list'); l.append(l.lastElementChild.cloneNode(true))");
    few(made, "an item with a button");
    let made = script(&mut h, "document.getElementById('list').lastElementChild.remove()");
    few(made, "the removal of an item with a button");
    // An item with a control that names the form.
    let made = script(&mut h, "const e = document.createElement('li'); e.innerHTML = '<input form=f required id=j>'; document.getElementById('list').append(e)");
    few(made, "an item with a control that names the form");
    script(&mut h, "document.getElementById('i').remove()");
    assert_eq!(color(&mut h, "#f"), RED);
    let made = script(&mut h, "document.getElementById('j').parentNode.remove()");
    few(made, "the removal of a control that names the form");
    assert_eq!(color(&mut h, "#f"), BLACK);
}

/// A `form` attribute that names an id: an element with that id comes and goes before the form.
#[test]
fn an_id_that_a_form_attribute_names() {
    let mut h = page(
        "form:invalid { color: red } input:invalid { color: red }",
        &format!("<div id=box></div><form id=f></form><input form=f required id=i><ul id=list>{}</ul>", items("<li>x <button>b</button></li>")),
    );
    assert_eq!(color(&mut h, "#f"), RED);
    let made = script(&mut h, "const d = document.createElement('div'); d.id = 'f'; d.className = 'first'; document.getElementById('box').append(d)");
    few(made, "an element with the id of the form");
    assert_eq!(color(&mut h, "form"), BLACK);
    let made = script(&mut h, "document.querySelector('.first').remove()");
    few(made, "the removal of the element with the id of the form");
    assert_eq!(color(&mut h, "form"), RED);
    // A second form with the same id before the first.
    let made = script(&mut h, "const g = document.createElement('form'); g.id = 'f'; g.className = 'second'; document.getElementById('box').append(g)");
    few(made, "a form with the same id");
    assert_eq!(color(&mut h, ".second"), RED);
    assert_eq!(color(&mut h, "main > form"), BLACK);
    // The id of a form changes.
    let made = script(&mut h, "document.querySelector('.second').id = 'g'");
    few(made, "a new id of a form");
    assert_eq!(color(&mut h, ".second"), BLACK);
    assert_eq!(color(&mut h, "main > form"), RED);
    // The `form` attribute of the control changes.
    let made = script(&mut h, "document.getElementById('i').setAttribute('form', 'g')");
    few(made, "a new form attribute");
    assert_eq!(color(&mut h, ".second"), RED);
    assert_eq!(color(&mut h, "main > form"), BLACK);
}

/// A tree with more ids than a change keeps (`dom::form_names`): each control and each form can change.
#[test]
fn a_tree_with_many_ids_that_a_form_attribute_names() {
    let ids: String = (0..100).map(|i| format!("<i id=n{i}>i</i>")).collect();
    let mut h = page("form:invalid { color: red }", &format!("<div id=box>{ids}<form id=f>one</form></div><form id=f class=two>two</form><input form=f required>"));
    assert_eq!(color(&mut h, ".two"), BLACK);
    script(&mut h, "globalThis.box = document.getElementById('box'); box.remove()");
    assert_eq!(color(&mut h, ".two"), RED);
    script(&mut h, "document.querySelector('main').prepend(box)");
    assert_eq!(color(&mut h, ".two"), BLACK);
    // A long id is more text than a change keeps.
    script(&mut h, "box.replaceChildren(box.lastElementChild); box.firstElementChild.id = 'g'.repeat(10000); document.querySelector('input').setAttribute('form', 'g'.repeat(10000))");
    assert_eq!(color(&mut h, ".two"), BLACK);
    assert_eq!(color(&mut h, "#box form"), RED);
    script(&mut h, "box.remove(); document.querySelector('.two').id = 'g'.repeat(10000)");
    assert_eq!(color(&mut h, ".two"), RED);
}

/// A form in a form: a control belongs to the nearest form.
#[test]
fn nested_forms() {
    // The inner form inherits the color of the outer form.
    let mut h = page(
        "form:invalid { color: red } form:valid { color: black }",
        &format!("<form id=outer><div id=d></div></form><input form=outer id=i><ul id=list>{}</ul>", items("<li>x <button>b</button></li>")),
    );
    let made = script(&mut h, "const f = document.createElement('form'); f.id = 'inner'; document.getElementById('d').append(f)");
    few(made, "a form in a form");
    let made = script(&mut h, "const e = document.createElement('input'); e.required = true; e.id = 'r'; document.getElementById('inner').append(e)");
    few(made, "a control in the inner form");
    assert_eq!(color(&mut h, "#inner"), RED);
    assert_eq!(color(&mut h, "#outer"), BLACK);
    let made = script(&mut h, "document.getElementById('d').append(document.getElementById('r'))");
    few(made, "a control from the inner form to the outer form");
    assert_eq!(color(&mut h, "#inner"), BLACK);
    assert_eq!(color(&mut h, "#outer"), RED);
    let made = script(&mut h, "document.getElementById('inner').remove()");
    few(made, "the removal of the inner form");
}

/// A radio button with a `form` attribute is in the group of the buttons of that form.
#[test]
fn a_radio_button_group_across_a_form_attribute() {
    let mut h = page(
        "input:invalid { color: red }",
        &format!("<div id=box></div><form id=f><input type=radio name=r required id=a></form><input type=radio name=r form=f id=b><ul id=list>{}</ul>", items("<li>x <button>b</button></li>")),
    );
    assert_eq!(color(&mut h, "#a"), RED);
    assert_eq!(color(&mut h, "#b"), RED);
    // The button `b` leaves the group: it is alone, and not required.
    let made = script(&mut h, "const d = document.createElement('div'); d.id = 'f'; d.className = 'first'; document.getElementById('box').append(d)");
    few(made, "an element with the id of the form");
    assert_eq!(color(&mut h, "#a"), RED);
    assert_eq!(color(&mut h, "#b"), BLACK);
    let made = script(&mut h, "document.querySelector('.first').remove()");
    few(made, "the removal of the element with the id of the form");
    assert_eq!(color(&mut h, "#b"), RED);
    // A required button that goes changes the buttons that stay.
    let made = script(&mut h, "document.getElementById('a').remove()");
    few(made, "the removal of the required button");
    assert_eq!(color(&mut h, "#b"), BLACK);
}

/// A radio button that comes or goes changes the validity of the buttons of its group.
#[test]
fn a_required_radio_button_comes_and_goes() {
    let mut h = page(
        "input:invalid { color: red }",
        &format!("<form><input type=radio name=r id=a></form><ul id=list>{}</ul>", items("<li>x <button>b</button></li>")),
    );
    assert_eq!(color(&mut h, "#a"), BLACK);
    let made = script(&mut h, "const e = document.createElement('input'); e.type = 'radio'; e.name = 'r'; e.required = true; e.id = 'b'; document.querySelector('form').append(e)");
    few(made, "a required button");
    assert_eq!(color(&mut h, "#a"), RED);
    let made = script(&mut h, "document.getElementById('b').remove()");
    few(made, "the removal of the required button");
    assert_eq!(color(&mut h, "#a"), BLACK);
}

/// A structural pseudo-class reads the place of an element: a child that comes or goes gives new styles only to the
/// children that match the key of its compound selector.
#[test]
fn a_structural_pseudo_class_reaches_only_the_children_with_its_key() {
    let mut h = page(".x:first-child { color: red } li.y:nth-child(3) b { color: red }", &format!("<ul id=list>{}</ul>", items("<li>x <b>b</b></li>")));
    let made = script(&mut h, "const e = document.createElement('li'); e.className = 'x'; e.id = 'new'; document.getElementById('list').prepend(e)");
    few(made, "an insertion at the start");
    assert_eq!(color(&mut h, "#new"), RED);
    let made = script(&mut h, "document.getElementById('i100').className = 'y'; document.getElementById('list').prepend(document.getElementById('i100'))");
    few(made, "a move to the start");
    assert_eq!(color(&mut h, "#i100 b"), BLACK);
    let made = script(&mut h, "document.getElementById('new').remove()");
    few(made, "a removal at the start");
    assert_eq!(color(&mut h, "#i100 b"), BLACK);
    let made = script(&mut h, "const l = document.getElementById('list'); l.insertBefore(document.getElementById('i100'), l.children[3])");
    few(made, "a move to the third place");
    assert_eq!(color(&mut h, "#i100 b"), RED);
}

/// A structural pseudo-class in a list gets the key of the compound selector around the list.
#[test]
fn a_structural_pseudo_class_in_a_list() {
    let mut h = page(".z:not(:last-child) { color: red } p:is(:first-child) { color: red }", &format!("<ul id=list>{}<li class=z id=z>z</li></ul>", items("<li>x</li>")));
    assert_eq!(color(&mut h, "#z"), BLACK);
    let made = script(&mut h, "document.getElementById('list').append(document.createElement('li'))");
    few(made, "an insertion at the end");
    assert_eq!(color(&mut h, "#z"), RED);
    let made = script(&mut h, "document.getElementById('list').lastElementChild.remove()");
    few(made, "a removal at the end");
    assert_eq!(color(&mut h, "#z"), BLACK);
}

/// `:first-child`, `:last-child`, and `:only-child` reach only the elements next to the place, and `:nth-child()` and
/// `:nth-last-child()` only one side (here only the items with the class `q`). One update can have many changes at
/// the same place.
#[test]
fn structural_pseudo_classes_at_each_place() {
    let mut h = page(
        "li:first-child { color: red } li:last-child { color: red } li:only-child { font-size: 30px } .q:nth-child(2) { color: blue } .q:nth-last-child(2) { color: green }",
        &format!("<ul id=list>{}</ul><ol id=one><li id=only>o</li></ol>", items("<li>x</li>")),
    );
    for (what, run) in [
        ("an insertion at the start", "l.prepend(n('a'))"),
        ("two insertions at the start", "l.prepend(n('b')); l.prepend(n('c'))"),
        ("an insertion in the middle", "l.insertBefore(n('d'), document.getElementById('i100'))"),
        ("an insertion at the end", "l.append(n('e'))"),
        ("two insertions at the end", "l.append(n('f')); l.append(n('g'))"),
        ("a removal at the start", "l.firstElementChild.remove()"),
        ("two removals at the start", "l.firstElementChild.remove(); l.firstElementChild.remove()"),
        ("a removal at the end", "l.lastElementChild.remove()"),
        ("two removals at the end", "l.lastElementChild.remove(); l.lastElementChild.remove()"),
        ("a removal in the middle", "document.getElementById('i100').remove()"),
        ("a move from the end to the start", "l.prepend(l.lastElementChild)"),
        ("a move from the start to the end", "l.append(l.firstElementChild)"),
        ("an insertion at the start and a removal at the end", "l.prepend(n('h')); l.lastElementChild.remove()"),
    ] {
        let made = script(&mut h, &format!("const l = document.getElementById('list'); const n = (id) => {{ const e = document.createElement('li'); e.id = id; e.className = 'q'; return e; }}; {run}"));
        few(made, what);
    }
    let made = script(&mut h, "document.getElementById('one').append(document.createElement('li'))");
    few(made, "a second child");
    assert_eq!(h.page.eval("getComputedStyle(document.getElementById('only')).fontSize").unwrap(), "16px");
    let made = script(&mut h, "document.getElementById('one').lastElementChild.remove()");
    few(made, "the removal of the second child");
    assert_eq!(h.page.eval("getComputedStyle(document.getElementById('only')).fontSize").unwrap(), "30px");
}

/// A structural pseudo-class at the left of a sibling combinator: a child that comes or goes changes the match of
/// the pseudo-class at a sibling, and the run of sibling combinators starts at that sibling, not at the place.
#[test]
fn a_structural_pseudo_class_at_the_left_of_a_sibling_combinator() {
    let list = |start: &str| format!("<ul id=list>{start}{}</ul>", items("<li>x</li>"));
    let mut h = page("li:first-child + li { color: red }", &list("<li id=a>a</li><li id=b>b</li><li id=c>c</li>"));
    assert_eq!((color(&mut h, "#b"), color(&mut h, "#c")), (RED.to_string(), BLACK.to_string()));
    let made = script(&mut h, "document.getElementById('a').remove()");
    few(made, "a removal of the first child");
    assert_eq!((color(&mut h, "#b"), color(&mut h, "#c")), (BLACK.to_string(), RED.to_string()));
    let made = script(&mut h, "document.getElementById('list').prepend(document.createElement('li'))");
    few(made, "an insertion at the start");
    assert_eq!((color(&mut h, "#b"), color(&mut h, "#c")), (RED.to_string(), BLACK.to_string()));

    // The pseudo-class reads each child after the place, and the subject has another key.
    let mut h = page(".x:nth-child(odd) + .y { color: red }", &list("<li id=a>a</li><li class=x>b</li><li class=y id=c>c</li>"));
    assert_eq!(color(&mut h, "#c"), BLACK);
    let made = script(&mut h, "document.getElementById('a').remove()");
    few(made, "a removal before an odd child");
    assert_eq!(color(&mut h, "#c"), RED);
    let made = script(&mut h, "document.getElementById('list').prepend(document.createElement('li'))");
    few(made, "an insertion before an odd child");
    assert_eq!(color(&mut h, "#c"), BLACK);

    // A general sibling combinator reaches each later sibling with the key of the subject.
    let mut h = page(".x:first-child ~ .z b { color: red }", &list("<li class=x id=a>a</li><li>b</li><li class=z id=z><b>z</b></li>"));
    assert_eq!(color(&mut h, "#z b"), RED);
    let made = script(&mut h, "const e = document.createElement('li'); e.id = 'new'; document.getElementById('list').prepend(e)");
    few(made, "an insertion before the first child");
    assert_eq!(color(&mut h, "#z b"), BLACK);
    let made = script(&mut h, "document.getElementById('new').remove()");
    few(made, "a removal before the first child");
    assert_eq!(color(&mut h, "#z b"), RED);
}

/// A selector that reads the value of a control does not reach the children of an element that is not a control.
#[test]
fn a_value_selector_and_a_list() {
    let mut h = page(
        "input:placeholder-shown ~ div li { color: red } textarea:placeholder-shown + p { color: red }",
        &format!("<ul id=list>{}</ul><input placeholder=a><div><ul><li>x</li></ul></div><textarea id=t placeholder=b></textarea><p id=after>p</p>", items("<li>x</li>")),
    );
    let made = script(&mut h, "document.getElementById('list').append(document.createElement('li'))");
    few(made, "an append");
    let made = script(&mut h, "document.getElementById('list').lastElementChild.remove()");
    few(made, "a removal");
    assert_eq!(h.page.eval("getComputedStyle(document.getElementById('after')).color").unwrap(), RED);
    script(&mut h, "document.getElementById('t').append('text')");
    assert_eq!(h.page.eval("getComputedStyle(document.getElementById('after')).color").unwrap(), BLACK);
}
