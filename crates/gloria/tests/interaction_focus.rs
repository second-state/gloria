//! The focus: the order of the Tab key, the focus by the pointer, `autofocus`, labels, the focus states, the scroll
//! that shows the element with the focus, and the state for the on-screen keyboard.

mod common;

use gloria::dom::DomTree;
use common::{harness, PLAIN};
use gloria::dom::ElementState;
use gloria::input::{sequential_focus_order, EnterKeyHint, TextInputKind};
use gloria::navigate::PageEvent;

fn focused_id(h: &common::Harness) -> Option<String> {
    h.page.focused().and_then(|n| h.page.dom().attr(n, "id").map(str::to_string))
}

#[test]
fn tab_order_follows_tabindex_then_the_tree() {
    let mut h = harness(&format!(
        "{PLAIN}<a id=link href='/x'>link</a> <a id=nohref>no</a> <input id=a> <button id=b>B</button>
         <input id=hidden type=hidden> <input id=off disabled> <div id=div tabindex=0>div</div>
         <span id=neg tabindex=-1>neg</span> <select id=s><option>1</select> <textarea id=t></textarea>
         <input id=two tabindex=2> <input id=one tabindex=1> <input id=two_b tabindex=2>
         <fieldset disabled><input id=in_fieldset></fieldset>
         <details><summary id=sum>more</summary><input id=closed></details>
         <input id=none style='display:none'>
         <input type=radio name=r id=r1><input type=radio name=r id=r2 checked><input type=radio name=r id=r3>"
    ));
    let dom = h.page.dom();
    let order: Vec<&str> = sequential_focus_order(dom).into_iter().map(|n| dom.attr(n, "id").unwrap()).collect();
    assert_eq!(order, ["one", "two", "two_b", "link", "a", "b", "div", "s", "t", "sum", "r2"]);

    h.key("Tab");
    assert_eq!(focused_id(&h).as_deref(), Some("one"));
    h.key("Tab");
    h.key("Tab");
    h.key("Tab");
    assert_eq!(focused_id(&h).as_deref(), Some("link"));
    h.key("Shift+Tab");
    assert_eq!(focused_id(&h).as_deref(), Some("two_b"));
    // The order is a ring.
    h.key("Shift+Tab");
    h.key("Shift+Tab");
    h.key("Shift+Tab");
    assert_eq!(focused_id(&h).as_deref(), Some("r2"));
    h.key("Tab");
    assert_eq!(focused_id(&h).as_deref(), Some("one"));
}

#[test]
fn tab_from_an_element_with_a_negative_tabindex_goes_on_in_tree_order() {
    let mut h = harness(&format!("{PLAIN}<input id=a> <span id=neg tabindex=-1>neg</span> <input id=b>"));
    h.click_id("neg");
    assert_eq!(focused_id(&h).as_deref(), Some("neg"));
    h.key("Tab");
    assert_eq!(focused_id(&h).as_deref(), Some("b"));
    h.click_id("neg");
    h.key("Shift+Tab");
    assert_eq!(focused_id(&h).as_deref(), Some("a"));
}

#[test]
fn a_pointer_press_focuses_the_nearest_focusable_ancestor() {
    let mut h = harness(&format!(
        "{PLAIN}<button id=b style='display:block;width:200px;height:40px'><span id=inner>press</span></button>
         <p id=p style='margin:0;height:40px'>text</p>"
    ));
    let r = h.rect("inner");
    h.down(r.x + 2.0, r.y + 2.0);
    assert_eq!(focused_id(&h).as_deref(), Some("b"));
    let state = h.page.dom().state(h.id("b"));
    assert!(state.contains(ElementState::FOCUS));
    // A button that the pointer focuses shows no focus ring.
    assert!(!state.contains(ElementState::FOCUS_VISIBLE));
    h.up(r.x + 2.0, r.y + 2.0);
    // A press on text that is not in a focusable element removes the focus.
    h.click_id("p");
    assert_eq!(h.page.focused(), None);
    assert!(!h.page.dom().state(h.id("b")).contains(ElementState::FOCUS));
    // The keyboard shows the ring.
    h.key("Tab");
    assert!(h.page.dom().state(h.id("b")).contains(ElementState::FOCUS_VISIBLE));
    assert_eq!(h.page.dom().style(h.id("b")).unwrap().outline_width, 1.0);
}

#[test]
fn a_text_control_shows_the_ring_for_the_pointer_and_focus_within_matches_its_ancestors() {
    let mut h = harness(&format!(
        "{PLAIN}<style>#box:focus-within{{background-color:rgb(1,2,3)}}</style><div id=box><input id=a></div><input id=b>"
    ));
    h.click_id("a");
    assert!(h.page.dom().state(h.id("a")).contains(ElementState::FOCUS_VISIBLE));
    assert_eq!(h.page.dom().style(h.id("box")).unwrap().background_color, gloria::css::values::CssColor::Rgba(gloria::geom::Color::rgb(1, 2, 3)));
    h.click_id("b");
    assert_ne!(h.page.dom().style(h.id("box")).unwrap().background_color, gloria::css::values::CssColor::Rgba(gloria::geom::Color::rgb(1, 2, 3)));
}

#[test]
fn autofocus_gives_the_focus_after_the_first_layout() {
    let mut h = harness(&format!("{PLAIN}<input id=a><input id=b autofocus><input id=c autofocus>"));
    assert_eq!(focused_id(&h).as_deref(), Some("b"));
    assert!(h.page.text_input_state().is_some());
    assert!(h.page.take_events().contains(&PageEvent::TextInputChanged));
}

#[test]
fn a_click_on_a_label_focuses_and_activates_its_control() {
    let mut h = harness(&format!(
        "{PLAIN}<label id=l1 for=t>Name</label><input id=t><br>
         <label id=l2><span id=l2text>Remember</span><input type=checkbox id=c></label><br>
         <label id=l3 for=r>Radio</label><input type=radio id=r name=g>"
    ));
    h.click_id("l1");
    assert_eq!(focused_id(&h).as_deref(), Some("t"));
    h.click_id("l2text");
    assert_eq!(focused_id(&h).as_deref(), Some("c"));
    assert!(h.checked("c"));
    // A click on the control in the label changes it one time, not two times.
    h.click_id("c");
    assert!(!h.checked("c"));
    h.click_id("l3");
    assert!(h.checked("r"));
}

#[test]
fn the_focus_scrolls_the_element_into_view() {
    let mut h = harness(&format!("{PLAIN}<input id=a><div style='height:1000px'></div><input id=b>"));
    assert_eq!(h.page.scroll_offset().y, 0.0);
    h.key("Tab");
    h.key("Tab");
    assert_eq!(focused_id(&h).as_deref(), Some("b"));
    let r = h.rect("b");
    assert!(h.page.scroll_offset().y > 0.0);
    assert!(r.y >= 0.0 && r.bottom() <= 300.0, "{r:?}");
    h.key("Shift+Tab");
    assert_eq!(h.page.scroll_offset().y, 0.0);
}

#[test]
fn the_text_input_state_tells_the_host_about_the_keyboard() {
    let mut h = harness(&format!(
        "{PLAIN}<form><input id=mail type=email value='a@b.c'><input id=pw type=password><input id=n type=number>
         <input id=tel type=tel><input id=url type=url><input id=q type=search><input id=num inputmode=numeric enterkeyhint=next>
         <input id=ro readonly value=x><textarea id=ta></textarea><input id=cb type=checkbox></form><input id=alone>"
    ));
    assert_eq!(h.page.text_input_state(), None);
    h.page.take_events();

    h.clock.advance(1000.0);
    let r = h.rect("mail");
    h.page.handle_event(gloria::page::InputEvent::PointerDown { x: r.x + 21.0, y: r.y + 5.0, button: gloria::page::PointerButton::Primary });
    let pump = h.page.pump();
    assert!(pump.text_input_changed);
    assert!(h.page.take_events().contains(&PageEvent::TextInputChanged));
    let state = h.page.text_input_state().expect("a text control has the focus");
    assert_eq!(state.kind, TextInputKind::Email);
    assert_eq!(state.enter_key_hint, EnterKeyHint::Go);
    assert_eq!(state.value, "a@b.c");
    assert_eq!(state.selection, (2, 2));
    assert_eq!(state.rect, r);
    assert_eq!((state.caret.x, state.caret.y), (r.x + 20.0, r.y));
    // Nothing changed: the next pump does not set the flag.
    assert!(!h.page.pump().text_input_changed);

    let mut kinds = Vec::new();
    for id in ["pw", "n", "tel", "url", "q", "num", "ta", "alone"] {
        h.click_id(id);
        let state = h.page.text_input_state().unwrap_or_else(|| panic!("{id} has no state"));
        kinds.push((state.kind, state.enter_key_hint));
    }
    assert_eq!(
        kinds,
        [
            (TextInputKind::Password, EnterKeyHint::Go),
            (TextInputKind::Number, EnterKeyHint::Go),
            (TextInputKind::Tel, EnterKeyHint::Go),
            (TextInputKind::Url, EnterKeyHint::Go),
            (TextInputKind::Search, EnterKeyHint::Search),
            (TextInputKind::Number, EnterKeyHint::Next),
            (TextInputKind::Multiline, EnterKeyHint::Enter),
            (TextInputKind::Text, EnterKeyHint::Done),
        ]
    );
    // A field that the user cannot change and a check box need no keyboard.
    h.click_id("ro");
    assert_eq!(h.page.text_input_state(), None);
    h.click_id("cb");
    assert_eq!(h.page.text_input_state(), None);
    // The state follows the value.
    h.click_id("alone");
    h.page.take_events();
    h.text("hi");
    assert_eq!(h.page.text_input_state().unwrap().value, "hi");
    assert_eq!(h.page.text_input_state().unwrap().selection, (2, 2));
    assert!(h.page.take_events().contains(&PageEvent::TextInputChanged));
}

/// The host makes the viewport smaller for its on-screen keyboard. The field that the user edits stays in view.
#[test]
fn a_smaller_viewport_keeps_the_text_control_in_view() {
    let mut h = harness(&format!("{PLAIN}<div style='height:250px'></div><input id=a><div style='height:600px'></div>"));
    h.click_id("a");
    assert_eq!(h.page.scroll_offset().y, 0.0);
    // The keyboard covers the lower half of a screen of 300 pixels.
    h.page.set_viewport(gloria::page::Viewport { width: 400.0, height: 150.0, device_pixel_ratio: 1.0 });
    h.settle();
    let state = h.page.text_input_state().expect("the field has the focus");
    assert!(state.rect.y >= 0.0 && state.rect.y + state.rect.height <= 150.0, "{:?}", state.rect);
    assert!(h.page.scroll_offset().y > 0.0);
}
