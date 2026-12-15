//! Undo and redo in a text control: each control keeps a bounded history of its edits.

mod common;

use common::{harness, Harness, PLAIN};

const FIELDS: &str = "<input id=a><textarea id=t></textarea><input id=r value=fixed readonly>
    <script>var log = []; for (const el of document.querySelectorAll('input, textarea')) el.addEventListener('input', (e) => log.push(e.inputType + ' ' + el.value));</script>";

fn fields() -> Harness {
    let mut h = harness(&format!("{PLAIN}{FIELDS}"));
    h.click_id("a");
    h
}

fn log(h: &mut Harness) -> String {
    h.page.eval("(() => { const out = log.join(', '); log.length = 0; return out; })()").unwrap()
}

#[test]
fn undo_takes_back_a_group_of_typed_text() {
    let mut h = fields();
    // Text that the user types without another action is one group.
    h.steps("type:h type:e type:y");
    log(&mut h);
    h.key("Ctrl+z");
    assert_eq!(h.marked("a"), "|");
    assert_eq!(log(&mut h), "historyUndo ");
    h.key("Ctrl+y");
    assert_eq!(h.marked("a"), "hey|");
    assert_eq!(log(&mut h), "historyRedo hey");
    // Nothing is left to do again. The key does no other thing.
    h.key("Ctrl+y");
    assert_eq!((h.marked("a"), log(&mut h)), ("hey|".to_string(), String::new()));
}

#[test]
fn a_move_of_the_caret_and_another_kind_of_edit_start_a_group() {
    let mut h = fields();
    h.steps("type:ab Left type:c type:d Backspace Backspace End type:! Shift+Home type:x");
    assert_eq!(h.marked("a"), "x|");
    // An entry of the history is the text and the selection before an edit.
    for state in ["]ab![", "ab|", "acd|b", "a|b", "|"] {
        h.key("Ctrl+z");
        assert_eq!(h.marked("a"), state);
    }
    // The start of the history: the key changes nothing.
    h.key("Ctrl+z");
    assert_eq!(h.marked("a"), "|");
    // Shift with the undo key is redo, and Meta is a command key too.
    h.steps("Ctrl+Shift+z Meta+Shift+z Meta+y");
    assert_eq!(h.marked("a"), "ab|");
    // A new edit removes the edits that the user took back.
    h.steps("type:Z Ctrl+y");
    assert_eq!(h.marked("a"), "abZ|");
    h.steps("Ctrl+z");
    assert_eq!(h.marked("a"), "ab|");
}

#[test]
fn cut_paste_and_a_line_break_are_in_the_history() {
    let mut h = fields();
    h.steps("type:one Ctrl+a Ctrl+x Ctrl+v Ctrl+v");
    assert_eq!(h.marked("a"), "oneone|");
    h.steps("Ctrl+z Ctrl+z Ctrl+z");
    assert_eq!(h.marked("a"), "[one]");
    h.click_id("t");
    h.steps("type:a Enter type:b Ctrl+z Ctrl+z");
    assert_eq!(h.marked("t"), "a|");
    // Each control has its own history.
    h.click_id("a");
    h.steps("Ctrl+a type:q Ctrl+z");
    assert_eq!((h.marked("a"), h.marked("t")), ("[one]".to_string(), "a|".to_string()));
}

#[test]
fn a_value_of_a_script_ends_the_history() {
    let mut h = fields();
    h.steps("type:abc");
    h.page.eval("document.getElementById('a').value = 'script'; 0").unwrap();
    h.key("Ctrl+z");
    assert_eq!(h.value("a"), "script");
    h.steps("type:! Ctrl+z");
    assert_eq!(h.value("a"), "script");
    // A control that the user cannot change has no undo.
    let r = h.id("r");
    h.page.focus_element(Some(r), true);
    h.key("Ctrl+z");
    assert_eq!(h.value("r"), "fixed");
}

#[test]
fn the_history_of_a_control_has_a_limit() {
    let mut h = fields();
    // Each word is a group: the caret moves between two words.
    for i in 0..150 {
        h.text(&format!("{}", i % 10));
        h.steps("Left Right");
    }
    for _ in 0..200 {
        h.key("Ctrl+z");
    }
    // The 100 last edits went back. The 50 edits before them stay.
    assert_eq!(h.value("a").len(), 50);
    // The functions of the page for a host with its own edit menu.
    assert!(h.page.redo());
    assert!(h.page.undo());
    assert!(!h.page.undo());
}
