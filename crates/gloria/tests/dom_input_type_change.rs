//! The steps when the `type` attribute of an `input` element changes state (HTML Standard, section 4.10.5): the
//! value modes `value`, `default`, `default/on`, and `filename`, the dirty value flag, the value sanitization
//! algorithm, and the selection of a control that becomes a text control.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

#[test]
fn a_value_goes_into_the_attribute_when_the_mode_becomes_default() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const make = (type) => { const i = document.createElement('input'); i.type = type; i.setAttribute('value', 'a'); return i; };
         const hidden = make('text'), check = make('email'), empty = make('text');
         hidden.value = 'typed';
         hidden.type = 'hidden';
         check.value = 'x@y';
         check.type = 'checkbox';
         empty.value = '';
         empty.type = 'radio';
         return [hidden.getAttribute('value'), hidden.value, check.getAttribute('value'), check.value, empty.getAttribute('value'), empty.value];",
    );
    assert_eq!(out, r#"["typed","typed","x@y","x@y","a","a"]"#);
}

#[test]
fn the_value_comes_from_the_attribute_when_the_mode_becomes_value() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const i = document.createElement('input');
         i.value = 'typed';
         i.type = 'submit';
         i.setAttribute('value', 'v');
         i.type = 'text';
         const a = i.value;
         // The dirty value flag is false: the value follows the attribute.
         i.setAttribute('value', 'w');
         const b = i.value;
         const c = document.createElement('input');
         c.type = 'checkbox';
         c.removeAttribute('type');
         const d = document.createElement('input');
         d.type = 'hidden';
         d.value = 'h';
         d.type = 'number';
         return [a, b, c.value, d.value];",
    );
    // `d` gets the attribute "h", and the sanitization of a number makes it empty.
    assert_eq!(out, r#"["v","w","",""]"#);
}

#[test]
fn a_change_in_the_value_mode_keeps_the_dirty_value_flag() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const i = document.createElement('input');
         i.setAttribute('value', '12');
         i.value = 'a b';
         i.type = 'number';
         const a = i.value;
         // The dirty value flag stays true: a new attribute does not change the value.
         i.setAttribute('value', '5');
         const t = document.createElement('input');
         t.setAttribute('type', 'search');
         t.value = 'q';
         t.type = 'url';
         t.setAttribute('value', 'z');
         return [a, i.value, t.value];",
    );
    assert_eq!(out, r#"["","","q"]"#);
}

#[test]
fn the_value_of_a_file_control_is_empty_and_comes_back_from_the_attribute() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const i = document.createElement('input');
         i.setAttribute('value', 'attr');
         i.value = 'typed';
         i.type = 'file';
         const a = i.value;
         i.type = 'text';
         return [a, i.value];",
    );
    assert_eq!(out, r#"["","attr"]"#);
}

#[test]
fn a_type_that_is_not_known_is_the_text_state() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const i = document.createElement('input');
         i.setAttribute('type', 'foo');
         i.value = 'a\\nb';
         const a = i.value;
         // The text state stays: the value and the flag do not change.
         i.value = 'c';
         i.setAttribute('type', 'TEXT');
         i.setAttribute('value', 'd');
         return [a, i.value, i.type];",
    );
    assert_eq!(out, r#"["ab","c","text"]"#);
}

#[test]
fn a_control_that_becomes_a_text_control_puts_the_selection_at_the_start() {
    let mut h = harness("<body><input id=e type=email value=abcdef><input id=t value=abcdef>");
    let out = eval(
        &mut h,
        "const e = document.getElementById('e'), t = document.getElementById('t');
         e.setSelectionRange(2, 4);
         t.setSelectionRange(2, 4);
         e.type = 'text';
         t.type = 'search';
         return [e.selectionStart, e.selectionEnd, t.selectionStart, t.selectionEnd];",
    );
    assert_eq!(out, "[0,0,2,4]");
}

#[test]
fn the_observers_see_the_change_of_the_value_attribute_after_the_change_of_the_type() {
    let mut h = harness("<body>");
    let out = eval(
        &mut h,
        "const i = document.createElement('input');
         i.setAttribute('value', 'a');
         i.value = 'b';
         const o = new MutationObserver(() => {});
         o.observe(i, { attributes: true, attributeOldValue: true });
         i.type = 'button';
         return o.takeRecords().map((r) => r.attributeName + ':' + r.oldValue);",
    );
    assert_eq!(out, r#"["type:null","value:a"]"#);
}
