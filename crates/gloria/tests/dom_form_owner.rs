//! The form owner of a control (HTML Standard, section 4.10.17.3, "reset the form owner"). The `form` attribute
//! applies only to a control that is connected. A control that is not connected has the nearest `form` ancestor,
//! or no form owner.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

const PAGE: &str = "<body><form id=f></form>";

#[test]
fn the_form_attribute_of_a_control_that_is_not_connected_has_no_effect() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const f = document.getElementById('f');
         const input = document.createElement('input');
         input.setAttribute('form', 'f');
         const alone = input.form;
         const g = document.createElement('form');
         g.append(input);
         const inForm = input.form === g;
         document.body.append(g);
         const inserted = input.form === f;
         g.remove();
         const removed = input.form === g;
         input.remove();
         return [alone, inForm, inserted, removed, input.form];",
    );
    assert_eq!(out, "[null,true,true,true,null]");
}

#[test]
fn the_elements_of_a_form_that_is_not_connected_have_the_controls_with_a_form_attribute() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const f = document.getElementById('f');
         const g = document.createElement('form');
         g.innerHTML = '<input form=f name=a>';
         const detached = [g.elements.length, g.elements.a === g.firstChild, f.elements.length];
         document.body.append(g);
         return [detached, [g.elements.length, f.elements.length, f.elements.a === g.firstChild]];",
    );
    assert_eq!(out, "[[1,true,0],[0,1,true]]");
}

#[test]
fn the_radio_group_of_a_control_that_is_not_connected_uses_its_ancestor_form() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const div = document.createElement('div');
         div.innerHTML = '<input type=radio name=r form=f id=a><form><input type=radio name=r form=f id=b></form>';
         const [a, b] = div.querySelectorAll('input');
         a.checked = true;
         b.checked = true;
         // The two buttons have different form owners: no form and the inner form.
         const detached = [a.checked, b.checked];
         document.body.append(div);
         // In the document, the two buttons have the form owner `f`: the insertion unchecks one of them.
         return [detached, a.checked !== b.checked, a.form === b.form];",
    );
    assert_eq!(out, "[[true,true],true,true]");
}

#[test]
fn a_radio_button_that_comes_into_the_document_joins_the_group_of_its_form_attribute() {
    let mut h = harness("<body><form id=f><input type=radio name=r id=b checked></form>");
    let out = eval(
        &mut h,
        "const b = document.getElementById('b');
         const g = document.createElement('form');
         g.innerHTML = '<input type=radio name=r form=f checked>';
         const a = g.firstChild;
         const before = [a.checked, b.checked];
         document.body.append(g);
         return [before, a.checked, b.checked];",
    );
    assert_eq!(out, "[[true,true],true,false]");
}

#[test]
fn the_form_attribute_names_a_form_of_the_document_of_the_control() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "const d = new DOMParser().parseFromString('<form id=f></form><input form=f>', 'text/html');
         const input = d.querySelector('input');
         return [input.form === d.querySelector('form'), d.querySelector('form').elements.length];",
    );
    assert_eq!(out, "[true,1]");
}

#[test]
fn a_form_associated_custom_element_that_is_not_connected_ignores_its_form_attribute() {
    let mut h = harness(PAGE);
    let out = eval(
        &mut h,
        "class X extends HTMLElement {
           static formAssociated = true;
           constructor() { super(); this.i = this.attachInternals(); }
         }
         customElements.define('x-c', X);
         const f = document.getElementById('f');
         const x = document.createElement('x-c');
         x.setAttribute('form', 'f');
         const alone = x.i.form;
         document.body.append(x);
         const inserted = x.i.form === f;
         x.remove();
         return [alone, inserted, x.i.form];",
    );
    assert_eq!(out, "[null,true,null]");
}
