//! The radio button group (HTML Standard, section 4.10.5.1.18): when a radio button is checked after a change,
//! the other buttons of its group lose their checkedness. The changes are a new checkedness, a new `name`, a new
//! form owner, a new type, and an insertion into a tree.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// `on(ids)`: the checkedness of the elements with the ids.
/// `a`, `b`, `c`, `f`, `o`, and `n` are the elements with these ids.
const ON: &str = "const on = (...ids) => ids.map((id) => document.getElementById(id).checked);
  const [a, b, c, f, o, n] = ['a', 'b', 'c', 'f', 'o', 'n'].map((id) => document.getElementById(id));";

#[test]
fn a_script_that_checks_a_radio_button_unchecks_the_others() {
    let mut h = harness("<body><input type=radio name=g id=a checked><input type=radio name=g id=b><input type=radio name=g id=c>");
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             b.checked = true;
             const one = on('a', 'b', 'c');
             c.checked = true;
             const two = on('a', 'b', 'c');
             c.checked = false;
             return [one, two, on('a', 'b', 'c')];"
        ),
    );
    assert_eq!(out, "[[false,true,false],[false,false,true],[false,false,false]]");
}

#[test]
fn the_checked_attribute_of_a_button_that_is_not_dirty_unchecks_the_others() {
    let mut h = harness("<body><input type=radio name=g id=a checked><input type=radio name=g id=b>");
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             b.setAttribute('checked', '');
             const one = on('a', 'b');
             // Another attribute does not give `a` its checkedness again.
             a.className = 'x';
             const two = on('a', 'b');
             // The loss of the checkedness does not make `a` dirty: its attribute checks it again.
             a.removeAttribute('checked');
             a.setAttribute('checked', '');
             const three = on('a', 'b');
             // A dirty button does not follow its attribute.
             b.checked = false;
             b.removeAttribute('checked');
             b.setAttribute('checked', '');
             return [one, two, three, on('a', 'b')];"
        ),
    );
    assert_eq!(out, "[[false,true],[false,true],[true,false],[true,false]]");
}

#[test]
fn the_parser_keeps_the_last_checked_button_of_a_group() {
    let mut h = harness("<body><form><input type=radio name=p id=a checked><input type=radio name=p id=b checked></form><input type=radio name=p id=c checked>");
    assert_eq!(eval(&mut h, &format!("{ON} return on('a', 'b', 'c');")), "[false,true,true]");
}

#[test]
fn a_new_name_puts_a_checked_button_into_a_group() {
    let mut h = harness("<body><input type=radio name=g id=a checked><input type=radio name=h id=b checked>");
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             const before = on('a', 'b');
             b.name = 'g';
             return [before, on('a', 'b')];"
        ),
    );
    assert_eq!(out, "[[true,true],[false,true]]");
}

#[test]
fn an_inserted_checked_button_unchecks_the_group_in_its_form_only() {
    let mut h = harness(
        "<body><form id=f><input type=radio name=g id=a checked></form><form id=f2><input type=radio name=g id=o checked></form>
         <input type=radio name=g id=n checked>",
    );
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             const nb = document.createElement('input');
             nb.type = 'radio';
             nb.name = 'g';
             nb.id = 'b';
             nb.checked = true;
             // A button that is not in the document is in a group of its own tree.
             const alone = on('a', 'o', 'n');
             const div = document.createElement('div');
             div.append(nb);
             f.append(div);
             const inserted = on('a', 'b', 'o', 'n');
             // The `form` attribute moves `o` into the form of `a` and `b`.
             o.setAttribute('form', 'f');
             return [alone, inserted, on('a', 'b', 'o', 'n')];"
        ),
    );
    assert_eq!(out, "[[true,true,true],[false,true,true,true],[false,false,true,true]]");
}

#[test]
fn a_checked_button_that_becomes_a_radio_button_unchecks_the_others() {
    let mut h = harness("<body><input type=radio name=g id=a checked><input type=checkbox name=g id=b checked>");
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             const before = on('a', 'b');
             b.type = 'radio';
             return [before, on('a', 'b')];"
        ),
    );
    assert_eq!(out, "[[true,true],[false,true]]");
}

#[test]
fn a_canceled_click_gives_the_group_its_old_state() {
    let mut h = harness("<body><input type=radio name=g id=a checked><input type=radio name=g id=b>");
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             let during;
             b.addEventListener('click', (e) => {{ during = on('a', 'b'); e.preventDefault(); }});
             b.click();
             const canceled = on('a', 'b');
             return [during, canceled];"
        ),
    );
    assert_eq!(out, "[[false,true],[true,false]]");
}

#[test]
fn a_reset_makes_the_buttons_follow_their_attributes_again() {
    let mut h = harness("<body><form id=f><input type=radio name=g id=a checked><input type=radio name=g id=b><input type=checkbox id=c></form>");
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             b.checked = true;
             c.checked = true;
             f.reset();
             const reset = on('a', 'b', 'c');
             // The dirty checkedness flags are false after the reset: the attributes change the buttons again.
             b.setAttribute('checked', '');
             c.setAttribute('checked', '');
             const set = on('a', 'b', 'c');
             c.removeAttribute('checked');
             return [reset, set, on('a', 'b', 'c')];"
        ),
    );
    assert_eq!(out, "[[true,false,false],[false,true,true],[false,true,false]]");
}

#[test]
fn a_reset_keeps_the_last_checked_button_of_a_group() {
    let mut h = harness("<body><form id=f><input type=radio name=g id=a><input type=radio name=g id=b><input type=radio name=g id=c></form>");
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             b.checked = false;
             c.checked = false;
             a.checked = true;
             // The attributes of a dirty button do not change it.
             b.setAttribute('checked', '');
             c.setAttribute('checked', '');
             const before = on('a', 'b', 'c');
             f.reset();
             return [before, on('a', 'b', 'c')];"
        ),
    );
    assert_eq!(out, "[[true,false,false],[false,false,true]]");
}

#[test]
fn a_new_id_moves_a_button_with_a_form_attribute_into_another_group() {
    let mut h = harness("<body><form id=o><input type=radio name=g id=a checked></form><input type=radio name=g form=f id=b checked>");
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             const before = on('a', 'b');
             // The form `o` gets the id that the `form` attribute of `b` names: `b` comes into the group of `a`.
             o.id = 'f';
             const set = on('a', 'b');
             a.checked = true;
             // The form loses the id: `b` is alone in a group again, and `a` stays checked.
             o.removeAttribute('id');
             const removed = on('a', 'b');
             b.checked = true;
             return [before, set, removed, on('a', 'b')];"
        ),
    );
    assert_eq!(out, "[[true,true],[false,true],[true,false],[true,true]]");
}

#[test]
fn an_element_with_the_id_that_comes_or_goes_changes_the_group_of_a_button() {
    let mut h = harness(
        "<body><form id=f><input type=radio name=g id=a></form><input type=radio name=g form=f id=b checked>
         <input type=radio name=g id=c checked>",
    );
    let out = eval(
        &mut h,
        &format!(
            "{ON}
             const before = on('a', 'b', 'c');
             // The first element with the id `f` is not a form now: `b` has no form owner, and it comes into the
             // group of `c`.
             const d = document.createElement('div');
             d.id = 'f';
             document.body.prepend(d);
             const inserted = on('a', 'b', 'c');
             a.checked = true;
             const checked = on('a', 'b', 'c');
             // The form is the first element with the id again: `b` comes back into the group of `a`.
             d.remove();
             return [before, inserted, checked, on('a', 'b', 'c')];"
        ),
    );
    assert_eq!(out, "[[false,true,true],[false,true,false],[true,true,false],[false,true,false]]");
}
