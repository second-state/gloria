//! The `value` setter of a text control (HTML Standard, section 4.10.5.4, the value mode `value`, and section
//! 4.10.11 for `textarea`): the setter sets the value and the dirty value flag, and the `input` element sanitizes
//! the value. If the value is different from the old value, the text entry cursor goes to the end of the text, and
//! no text is selected. The value is not an attribute, so a MutationObserver gets no record.

mod common;

use common::{harness, Harness};

fn eval(h: &mut Harness, code: &str) -> String {
    h.page.eval(&format!("JSON.stringify((() => {{ {code} }})())")).unwrap_or_else(|e| panic!("{code}: {e}"))
}

/// `sel(el)`: the selection of a control as `[start, end]`.
const SEL: &str = "const sel = (el) => [el.selectionStart, el.selectionEnd];";

#[test]
fn a_new_value_puts_the_cursor_at_the_end_of_an_input() {
    let mut h = harness("<body><input id=i value=abc>");
    let out = eval(
        &mut h,
        &format!(
            "{SEL}
             const i = document.getElementById('i');
             i.setSelectionRange(1, 2);
             // The same value does not move the cursor.
             i.value = 'abc';
             const same = sel(i);
             // The value after the sanitization is the old value: the cursor does not move.
             i.value = 'a\\nbc';
             const clean = sel(i);
             i.value = 'wxyz';
             const other = sel(i);
             // The offsets are UTF-16 code units.
             i.setSelectionRange(0, 0);
             i.value = 'a\\u{{1F600}}';
             return [same, clean, other, sel(i)];"
        ),
    );
    assert_eq!(out, "[[1,2],[1,2],[4,4],[3,3]]");
}

#[test]
fn a_new_value_puts_the_cursor_at_the_end_of_a_textarea() {
    let mut h = harness("<body><textarea id=t>hello</textarea>");
    let out = eval(
        &mut h,
        &format!(
            "{SEL}
             const t = document.getElementById('t');
             t.setSelectionRange(1, 3);
             t.value = 'hello';
             const same = sel(t);
             t.value = 'hi';
             return [same, sel(t)];"
        ),
    );
    assert_eq!(out, "[[1,3],[2,2]]");
}

#[test]
fn the_same_value_makes_the_value_dirty_and_makes_no_mutation_record() {
    let mut h = harness("<body><input id=i value=a>");
    let out = eval(
        &mut h,
        "const i = document.getElementById('i');
         const observer = new MutationObserver(() => {});
         observer.observe(i, { attributes: true, characterData: true, childList: true, subtree: true });
         i.value = 'a';
         i.value = 'b';
         const records = observer.takeRecords().length;
         i.value = 'a';
         // The dirty value flag is true: the attribute does not change the value.
         i.setAttribute('value', 'c');
         return [records, i.value, i.getAttribute('value')];",
    );
    assert_eq!(out, r#"[0,"a","c"]"#);
}
