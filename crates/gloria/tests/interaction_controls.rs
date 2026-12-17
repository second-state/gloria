//! The controls that are not text controls: check boxes, radio buttons, `select`, `details`, disabled controls,
//! and the validation of a form.

mod common;

use gloria::dom::DomTree;
use common::{harness, PLAIN, ORIGIN};
use gloria::forms::{self, ValidationProblem};
use gloria::navigate::PageEvent;
use gloria::page::InputEvent;

#[test]
fn a_check_box_changes_by_the_pointer_and_by_the_space_key() {
    let mut h = harness(&format!("{PLAIN}<input type=checkbox id=c><input type=checkbox id=d checked disabled>"));
    h.click_id("c");
    assert!(h.checked("c"));
    assert_eq!(h.page.focused(), Some(h.id("c")));
    h.key("Space");
    assert!(!h.checked("c"));
    // The page does not scroll for the Space key of a check box, and a disabled check box does not change.
    assert_eq!(h.page.scroll_offset().y, 0.0);
    h.click_id("d");
    assert!(h.checked("d"));
}

#[test]
fn a_press_and_a_release_on_two_elements_is_not_a_click() {
    let mut h = harness(&format!("{PLAIN}<input type=checkbox id=c style='margin-right:50px'><input type=checkbox id=d>"));
    let (c, d) = (h.rect("c"), h.rect("d"));
    h.down(c.x + 5.0, c.y + 5.0);
    h.up(d.x + 5.0, d.y + 5.0);
    assert!(!h.checked("c") && !h.checked("d"));
}

#[test]
fn radio_buttons_are_exclusive_in_their_group() {
    let mut h = harness(&format!(
        "{PLAIN}<form id=f1><input type=radio name=g id=a1 checked><input type=radio name=g id=a2><input type=radio name=g id=a3 disabled>
           <input type=radio name=other id=o checked></form>
         <form id=f2><input type=radio name=g id=b1 checked><input type=radio name=g id=b2></form>
         <input type=radio name=g id=c1 checked><input type=radio name=g id=c2 form=f2><input type=radio id=n1 checked><input type=radio id=n2>"
    ));
    h.click_id("a2");
    // Only the buttons with the same name and the same form owner change.
    assert_eq!([h.checked("a1"), h.checked("a2"), h.checked("o")], [false, true, true]);
    assert_eq!([h.checked("b1"), h.checked("c1")], [true, true]);
    // The `form` attribute puts `c2` into the second form.
    h.click_id("c2");
    assert_eq!([h.checked("b1"), h.checked("c2"), h.checked("c1"), h.checked("a2")], [false, true, true, true]);
    // Radio buttons without a name are not a group.
    h.click_id("n2");
    assert_eq!([h.checked("n1"), h.checked("n2")], [true, true]);
    // A click on a checked radio button keeps it checked.
    h.click_id("a2");
    assert!(h.checked("a2"));
    // The arrow keys move the checkedness and the focus. They do not go to a disabled button.
    h.key("Down");
    assert_eq!([h.checked("a1"), h.checked("a2")], [true, false]);
    assert_eq!(h.page.focused(), Some(h.id("a1")));
    h.key("Up");
    assert_eq!([h.checked("a1"), h.checked("a2")], [false, true]);
}

const SELECT: &str = "<select id=s name=s><option>one<option selected>two<option disabled>three<option value=4>four</select>
    <input type=checkbox id=c style='position:absolute;left:300px;top:200px'>";

#[test]
fn a_drop_down_list_opens_and_selects_by_the_pointer() {
    let mut h = harness(&format!("{PLAIN}{SELECT}"));
    assert_eq!(h.value("s"), "two");
    assert_eq!(h.texts(), ["two"]);
    let r = h.rect("s");
    assert_eq!((r.y, r.height), (0.0, 22.0));
    h.down(r.x + 5.0, 10.0);
    h.up(r.x + 5.0, 10.0);
    // The list is below the control. A row is 30 pixels high, and the list has a border of 1 pixel.
    assert_eq!(h.texts(), ["two", "one", "two", "three", "four"]);
    // A press on a disabled option selects nothing, and the list stays open.
    h.click(10.0, 22.0 + 2.0 * 30.0 + 15.0);
    assert_eq!(h.value("s"), "two");
    assert_eq!(h.texts().len(), 5);
    h.click(10.0, 22.0 + 3.0 * 30.0 + 15.0);
    assert_eq!(h.value("s"), "4");
    assert_eq!(h.texts(), ["four"]);
    assert_eq!(h.page.dom().selected_index(h.id("s")), Some(3));

    // A press at another place closes the list. The element at that place does not get the press.
    h.clock.advance(1000.0);
    h.click(r.x + 5.0, 10.0);
    assert_eq!(h.texts().len(), 5);
    h.click_id("c");
    assert_eq!(h.texts(), ["four"]);
    assert!(!h.checked("c"));
    h.click_id("c");
    assert!(h.checked("c"));
}

#[test]
fn a_drop_down_list_works_with_the_keyboard() {
    let mut h = harness(&format!("{PLAIN}{SELECT}"));
    h.key("Tab");
    assert_eq!(h.page.focused(), Some(h.id("s")));
    // Without the list, the arrows change the value. They do not stop at a disabled option.
    h.key("Down");
    assert_eq!(h.value("s"), "4");
    h.key("Down");
    assert_eq!(h.value("s"), "4");
    h.key("Up");
    assert_eq!(h.value("s"), "two");
    h.key("Home");
    assert_eq!(h.value("s"), "one");
    // Space opens the list. The arrows move the highlight, and the value changes at Enter.
    h.key("Space");
    assert_eq!(h.texts().len(), 5);
    h.key("Down");
    assert_eq!(h.value("s"), "one");
    h.key("Enter");
    assert_eq!(h.value("s"), "two");
    assert_eq!(h.texts(), ["two"]);
    // Escape closes the list and keeps the value.
    h.key("Enter");
    h.key("End");
    h.key("Escape");
    assert_eq!(h.value("s"), "two");
    assert_eq!(h.texts(), ["two"]);
    assert_eq!(h.page.scroll_offset().y, 0.0);
}

#[test]
fn a_list_box_shows_its_options_and_selects_by_the_pointer() {
    let mut h = harness(&format!(
        "{PLAIN}<select id=one size=3><option id=a>alpha<option id=b selected>beta<option id=c>gamma<option id=d>delta</select>
         <select id=many multiple><option id=m1 selected>red<option id=m2>green<option id=m3 disabled>blue</select>"
    ));
    // The options are boxes in the list box. It has the height of its rows.
    assert_eq!(h.rect("one").height, 75.0);
    assert_eq!(h.rect("many").height, 100.0);
    assert_eq!(h.rect("b").y, 25.0);
    assert!(h.texts().contains(&"gamma".to_string()));
    h.click_id("c");
    assert_eq!(h.value("one"), "gamma");
    assert!(!h.page.dom().option_selected(h.id("b")));
    h.key("Up");
    assert_eq!(h.value("one"), "beta");
    // A press in a list box with `multiple` changes one option.
    h.click_id("m2");
    assert!(h.page.dom().option_selected(h.id("m1")) && h.page.dom().option_selected(h.id("m2")));
    h.click_id("m1");
    assert!(!h.page.dom().option_selected(h.id("m1")));
    h.click_id("m3");
    assert!(!h.page.dom().option_selected(h.id("m3")));
}

#[test]
fn a_summary_opens_and_closes_its_details() {
    let mut h = harness(&format!("{PLAIN}<details id=d><summary id=s>More</summary><p id=p>Hidden text</p></details>"));
    assert!(h.page.dom().layout_rect(h.id("p")).is_none());
    h.click_id("s");
    assert!(h.page.dom().has_attr(h.id("d"), "open"));
    assert!(h.page.dom().layout_rect(h.id("p")).is_some());
    h.key("Enter");
    assert!(!h.page.dom().has_attr(h.id("d"), "open"));
    assert!(h.page.dom().layout_rect(h.id("p")).is_none());
}

#[test]
fn disabled_controls_and_disabled_fieldsets() {
    let h = harness(&format!(
        "{PLAIN}<fieldset disabled><legend><input id=in_legend></legend><input id=in_set><button id=b>B</button>
           <fieldset><select id=nested><option>x</select></fieldset></fieldset>
         <fieldset><input id=free></fieldset><input id=own disabled>
         <select><optgroup disabled><option id=in_group>g</option></optgroup><option id=opt disabled>o</option></select>
         <style>input:disabled{{color:rgb(9,9,9)}}</style>"
    ));
    let dom = h.page.dom();
    let disabled = |id: &str| forms::is_disabled(dom, h.id(id));
    assert_eq!(
        [disabled("in_legend"), disabled("in_set"), disabled("b"), disabled("nested"), disabled("free"), disabled("own")],
        [false, true, true, true, false, true]
    );
    assert!(disabled("in_group") && disabled("opt"));
    // The style system uses the same rule for `:disabled`.
    let color = |id: &str| dom.style(h.id(id)).unwrap().color;
    assert_eq!(color("in_set"), gloria::geom::Color::rgb(9, 9, 9));
    assert_ne!(color("in_legend"), gloria::geom::Color::rgb(9, 9, 9));
}

#[test]
fn the_types_without_an_editor_have_a_box() {
    let mut h = harness(&format!(
        "{PLAIN}<input id=range type=range><input id=color type=color><input id=file type=file>
         <input id=date type=date value=2026-12-11><input id=time type=time>"
    ));
    for id in ["range", "color", "file", "date", "time"] {
        let r = h.rect(id);
        assert!(r.width > 0.0 && r.height > 0.0, "{id}: {r:?}");
    }
    // The date type is a text control in this round.
    h.click_id("date");
    h.steps("End type:x");
    assert_eq!(h.value("date"), "2026-12-11x");
    // A range has no editor: keys and text do not change it. Its value is the middle of 0 and 100.
    h.click_id("range");
    h.text("5");
    assert_eq!(h.value("range"), "50");
}

fn problem(html: &str) -> Option<ValidationProblem> {
    let h = harness(&format!("{PLAIN}<form>{html}</form>"));
    forms::validate(h.page.dom(), h.id("x")).map(|(p, _)| p)
}

#[test]
fn constraint_validation_finds_the_problem_of_a_control() {
    use ValidationProblem::*;
    assert_eq!(problem("<input id=x required>"), Some(ValueMissing));
    assert_eq!(problem("<input id=x required value=a>"), None);
    assert_eq!(problem("<input id=x>"), None);
    assert_eq!(problem("<input id=x required disabled>"), None);
    assert_eq!(problem("<input id=x required readonly>"), None);
    assert_eq!(problem("<input id=x type=hidden required>"), None);
    assert_eq!(problem("<textarea id=x required></textarea>"), Some(ValueMissing));
    assert_eq!(problem("<input id=x type=checkbox required>"), Some(ValueMissing));
    assert_eq!(problem("<input id=x type=checkbox required checked>"), None);
    assert_eq!(problem("<input id=x type=radio name=r required><input type=radio name=r>"), Some(ValueMissing));
    assert_eq!(problem("<input id=x type=radio name=r><input type=radio name=r required checked>"), None);
    assert_eq!(problem("<select id=x required><option value=''>Choose<option>a</select>"), Some(ValueMissing));
    assert_eq!(problem("<select id=x required><option value=''>Choose<option selected>a</select>"), None);
    assert_eq!(problem("<input id=x type=email value='a@b.example'>"), None);
    assert_eq!(problem("<input id=x type=email value='a b@c'>"), Some(TypeMismatch));
    assert_eq!(problem("<input id=x type=email value='nobody'>"), Some(TypeMismatch));
    assert_eq!(problem("<input id=x type=email multiple value='a@b.c, d@e.f'>"), None);
    assert_eq!(problem("<input id=x type=url value='https://example.com/a'>"), None);
    assert_eq!(problem("<input id=x type=url value='example.com'>"), Some(TypeMismatch));
    assert_eq!(problem("<input id=x type=number value='12.5'>"), None);
    assert_eq!(problem("<input id=x type=number value='-1e3'>"), None);
    // The value sanitization algorithm makes the value empty. Bad input comes only from text that the user typed.
    assert_eq!(problem("<input id=x type=number value='12a'>"), None);
    assert_eq!(problem("<input id=x type=number value='12a' required>"), Some(ValueMissing));
    assert_eq!(problem("<input id=x type=number value='4' min=5>"), Some(RangeUnderflow));
    assert_eq!(problem("<input id=x type=number value='11' max=10>"), Some(RangeOverflow));
    assert_eq!(problem("<input id=x type=number value='7' min=5 max=10>"), None);
    // The length limits apply only after the user changed the value.
    assert_eq!(problem("<input id=x minlength=4 value=ab>"), None);
}

#[test]
fn a_form_that_is_not_valid_does_not_submit() {
    let mut h = harness(&format!(
        "{PLAIN}<form action=/go><input id=name name=name required><input id=mail name=mail type=email minlength=8>
         <button id=go>Go</button><button id=skip formnovalidate>Skip</button></form>"
    ));
    h.page.take_events();
    h.net.take_requests();
    h.click_id("go");
    assert!(h.net.requests().is_empty());
    let name = h.id("name");
    assert_eq!(h.page.focused(), Some(name));
    assert_eq!(h.page.validation_message(), Some((name, "Fill in this field.")));
    assert!(h.page.take_events().contains(&PageEvent::ValidationFailed {
        node: name,
        problem: ValidationProblem::ValueMissing,
        message: "Fill in this field.".to_string()
    }));
    // The page paints the message.
    assert!(h.texts().contains(&"Fill in this field.".to_string()));
    // The next key removes the message.
    h.text("Li");
    h.key("Right");
    assert_eq!(h.page.validation_message(), None);
    assert!(!h.texts().contains(&"Fill in this field.".to_string()));

    h.click_id("mail");
    h.text("a@b");
    h.key("Enter");
    assert!(h.net.requests().is_empty());
    assert_eq!(h.page.validation_message().map(|(n, _)| n), Some(h.id("mail")));
    h.page.handle_event(InputEvent::Text("c.example".to_string()));
    h.settle();
    h.key("Enter");
    let requests = h.net.take_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url, format!("{ORIGIN}/go?name=Li&mail=a%40bc.example"));
}

#[test]
fn novalidate_and_formnovalidate_skip_the_validation() {
    let mut h = harness(&format!(
        "{PLAIN}<form action=/a><input name=n required><button id=go>Go</button><button id=skip formnovalidate>Skip</button></form>
         <form action=/b novalidate><input name=n required><button id=go2>Go</button></form>"
    ));
    h.net.take_requests();
    h.click_id("skip");
    assert_eq!(h.net.take_requests()[0].url, format!("{ORIGIN}/a?n="));
    let mut h = harness(&format!("{PLAIN}<form action=/b novalidate><input name=n required><button id=go2>Go</button></form>"));
    h.click_id("go2");
    assert_eq!(h.net.take_requests()[0].url, format!("{ORIGIN}/b?n="));
}

#[test]
fn the_drop_down_list_shows_the_labels_of_the_option_groups() {
    let mut h = harness(&format!(
        "{PLAIN}<select id=s><option>none<optgroup label=Fruit><option>apple<option>pear</optgroup>
         <optgroup label=Metal disabled><option>iron</optgroup><option>last</select>"
    ));
    let rows = |h: &common::Harness| -> Vec<(String, f32, f32)> {
        h.page.display_list().items.iter().filter_map(|i| match i {
            gloria::paint::DisplayItem::Text { text, origin, .. } => Some((text.clone(), origin.x, origin.y)),
            _ => None,
        }).collect()
    };
    h.key("Tab");
    h.key("Space");
    let list = rows(&h);
    let names: Vec<&str> = list.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(names, ["none", "none", "Fruit", "apple", "pear", "Metal", "iron", "last"]);
    // The rows are in order from the top. An option of a group starts to the right of an option without a group.
    assert!(list[1..].windows(2).all(|w| w[0].2 < w[1].2));
    assert_eq!(list[1].1, list[2].1);
    assert!(list[3].1 > list[1].1 && list[4].1 == list[3].1 && list[7].1 == list[1].1);
    // The arrows do not stop at a label, and they do not stop at an option of a disabled group.
    h.steps("Down Down Down Enter");
    assert_eq!(h.value("s"), "last");
    // A press on a label selects nothing, and the list stays open. A press on an option of a group selects it.
    h.key("Space");
    let (x, label, pear) = (list[2].1 + 2.0, list[2].2 - 4.0, list[4].2 - 4.0);
    h.click(x, label);
    assert_eq!(h.value("s"), "last");
    assert_eq!(rows(&h).len(), 8);
    h.click(x, pear);
    assert_eq!(h.value("s"), "pear");
    assert_eq!(h.texts(), ["pear"]);
}
