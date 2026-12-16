//! The events of a composition of the input method (UI Events, section 3.8.5): `compositionstart`,
//! `compositionupdate`, and `compositionend`, in their order with `keydown`, `beforeinput`, `input`, and `keyup`.
//!
//! A character is 10px wide and a line is 20px high (`common`).

mod common;

use common::{harness, Harness, PLAIN};
use gloria::page::InputEvent;
use gloria::paint::DisplayItem;

/// The events go into `log`: the type, then the data and the input type of an input event, the data of a
/// composition event, or the key of a key event, then `c` if `isComposing` is true.
const LOG: &str = "<script>var log = [];
    for (const type of ['keydown', 'keyup', 'beforeinput', 'input', 'compositionstart', 'compositionupdate', 'compositionend'])
        document.addEventListener(type, (e) => {
            let t = e.type;
            if (e instanceof InputEvent) t += ` ${e.inputType} ${JSON.stringify(e.data)}`;
            else if (e instanceof CompositionEvent) t += ` ${JSON.stringify(e.data)}`;
            else t += ` ${e.key} ${e.keyCode}`;
            log.push(t + (e.isComposing ? ' c' : '') + (e.cancelable ? ' !' : ''));
        });
    for (const e of document.querySelectorAll('[id]')) window[e.id] = e;</script>";

fn eval(h: &mut Harness, script: &str) -> String {
    h.page.eval(script).unwrap()
}

fn log(h: &mut Harness) -> Vec<String> {
    eval(h, "log.splice(0).join(';')").split(';').map(str::to_string).filter(|s| !s.is_empty()).collect()
}

fn compose(h: &mut Harness, text: &str) {
    h.page.handle_event(InputEvent::Composition { text: text.to_string(), cursor: text.len() });
    h.settle();
}

#[test]
fn the_interface() {
    let mut h = harness(&format!("{PLAIN}{LOG}"));
    assert_eq!(
        eval(&mut h, "const e = new CompositionEvent('compositionupdate', { data: 'ni', bubbles: true }); [e.data, e.bubbles, e instanceof UIEvent, new CompositionEvent('x').data === '', String(e)].join()"),
        "ni,true,true,true,[object CompositionEvent]"
    );
}

#[test]
fn a_composition_in_a_text_control() {
    let mut h = harness(&format!("{PLAIN}<input id=t value=abc>{LOG}"));
    eval(&mut h, "t.focus(); t.setSelectionRange(2, 2); 0");
    h.settle();
    compose(&mut h, "n");
    assert_eq!(
        log(&mut h),
        [
            "keydown Process 229 !",
            "compositionstart \"\" !",
            "beforeinput insertCompositionText \"n\" c",
            "compositionupdate \"n\"",
            "input insertCompositionText \"n\" c",
            "keyup Process 229 c !",
        ]
    );
    compose(&mut h, "ni");
    assert_eq!(
        log(&mut h),
        [
            "keydown Process 229 c !",
            "beforeinput insertCompositionText \"ni\" c",
            "compositionupdate \"ni\"",
            "input insertCompositionText \"ni\" c",
            "keyup Process 229 c !",
        ]
    );
    // The text of the composition is not in the value.
    assert_eq!(h.value("t"), "abc");
    // The text that the user accepts ends the session.
    h.page.handle_event(InputEvent::Text("\u{4f60}".to_string()));
    h.settle();
    assert_eq!(
        log(&mut h),
        [
            "keydown Process 229 c !",
            "beforeinput insertCompositionText \"\u{4f60}\" c",
            "compositionupdate \"\u{4f60}\"",
            "input insertCompositionText \"\u{4f60}\" c",
            "compositionend \"\u{4f60}\"",
            "keyup Process 229 !",
        ]
    );
    assert_eq!(h.value("t"), "ab\u{4f60}c");
    // A `CompositionEnd` after the text does nothing: the session is at its end.
    h.page.handle_event(InputEvent::CompositionEnd);
    assert_eq!(log(&mut h), [] as [&str; 0]);
    // The next text is text without a composition.
    h.page.handle_event(InputEvent::Text("x".to_string()));
    assert_eq!(log(&mut h), ["keydown Unidentified 229 !", "beforeinput insertText \"x\" !", "input insertText \"x\"", "keyup Unidentified 229 !"]);
}

#[test]
fn the_accepted_text_is_the_text_of_the_last_update() {
    let mut h = harness(&format!("{PLAIN}<input id=t>{LOG}"));
    eval(&mut h, "t.focus(); 0");
    compose(&mut h, "abc");
    log(&mut h);
    h.page.handle_event(InputEvent::Text("abc".to_string()));
    // No `compositionupdate` event: the text did not change.
    assert_eq!(
        log(&mut h),
        ["keydown Process 229 c !", "beforeinput insertCompositionText \"abc\" c", "input insertCompositionText \"abc\" c", "compositionend \"abc\"", "keyup Process 229 !"]
    );
    assert_eq!(h.value("t"), "abc");
}

#[test]
fn a_composition_that_ends_without_text() {
    let mut h = harness(&format!("{PLAIN}<input id=t value=abcd>{LOG}"));
    eval(&mut h, "t.focus(); t.setSelectionRange(1, 3); 0");
    compose(&mut h, "x");
    // The data of `compositionstart` is the selected text, and the composition replaces it.
    assert_eq!(log(&mut h)[1], "compositionstart \"bc\" !");
    assert_eq!(h.value("t"), "ad");
    h.page.handle_event(InputEvent::CompositionEnd);
    assert_eq!(
        log(&mut h),
        ["keydown Process 229 c !", "beforeinput deleteCompositionText null c", "compositionupdate \"\"", "input deleteCompositionText null c", "compositionend \"\"", "keyup Process 229 !"]
    );
    assert_eq!(h.value("t"), "ad");
    // An empty text ends a composition too.
    compose(&mut h, "y");
    log(&mut h);
    compose(&mut h, "");
    assert!(log(&mut h).contains(&"compositionend \"\"".to_string()));
}

#[test]
fn a_key_and_a_canceled_start_end_the_composition() {
    let mut h = harness(&format!("{PLAIN}<input id=t value=ab>{LOG}"));
    eval(&mut h, "t.focus(); t.setSelectionRange(2, 2); 0");
    compose(&mut h, "n");
    log(&mut h);
    h.key("ArrowLeft");
    let events = log(&mut h);
    assert_eq!(events[..5], ["beforeinput deleteCompositionText null c", "compositionupdate \"\"", "input deleteCompositionText null c", "compositionend \"\"", "keydown ArrowLeft 37 !"]);
    assert_eq!(h.marked("t"), "a|b");
    // A listener cancels `compositionstart`: no session starts, and the text does not show.
    eval(&mut h, "t.addEventListener('compositionstart', (e) => e.preventDefault()); 0");
    compose(&mut h, "n");
    assert_eq!(log(&mut h), ["keydown Process 229 !", "compositionstart \"\" !", "keyup Process 229 !"]);
    assert_eq!(h.texts(), ["ab"]);
}

#[test]
fn a_composition_in_an_editing_host() {
    let mut h = harness(&format!("{PLAIN}<div id=e contenteditable>ab</div>{LOG}"));
    eval(&mut h, "e.focus(); getSelection().collapse(e.firstChild, 1); 0");
    h.settle();
    compose(&mut h, "n");
    assert_eq!(
        log(&mut h),
        [
            "keydown Process 229 !",
            "compositionstart \"\" !",
            "beforeinput insertCompositionText \"n\" c",
            "compositionupdate \"n\"",
            "input insertCompositionText \"n\" c",
            "keyup Process 229 c !",
        ]
    );
    // The text of the composition is in the document, with a line under it from 10 to 20.
    assert_eq!(eval(&mut h, "e.textContent"), "anb");
    let line = |h: &Harness| {
        h.page.display_list().items.iter().find_map(|i| match i {
            DisplayItem::Line { from, to, .. } => Some((from.x, to.x)),
            _ => None,
        })
    };
    assert_eq!(line(&h), Some((10.0, 20.0)));
    compose(&mut h, "ni");
    assert_eq!(line(&h), Some((10.0, 30.0)));
    log(&mut h);
    h.page.handle_event(InputEvent::Text("\u{4f60}".to_string()));
    h.settle();
    assert_eq!(
        log(&mut h),
        [
            "keydown Process 229 c !",
            "beforeinput insertCompositionText \"\u{4f60}\" c",
            "compositionupdate \"\u{4f60}\"",
            "input insertCompositionText \"\u{4f60}\" c",
            "compositionend \"\u{4f60}\"",
            "keyup Process 229 !",
        ]
    );
    assert_eq!(eval(&mut h, "e.textContent"), "a\u{4f60}b");
    assert_eq!(line(&h), None);
    // The end without text removes the text of the composition.
    compose(&mut h, "x");
    log(&mut h);
    h.page.handle_event(InputEvent::CompositionEnd);
    h.settle();
    assert_eq!(
        log(&mut h),
        ["keydown Process 229 c !", "beforeinput deleteCompositionText \"\" c", "compositionupdate \"\"", "input deleteCompositionText \"\" c", "compositionend \"\"", "keyup Process 229 !"]
    );
    assert_eq!(eval(&mut h, "e.textContent"), "a\u{4f60}b");
    // The composition that left no text is not a step of the history. One undo takes the text of the first
    // composition back.
    assert!(h.page.undo());
    assert_eq!(eval(&mut h, "e.textContent"), "ab");
    assert!(!h.page.undo());
}

#[test]
fn the_events_come_only_from_the_user() {
    let mut h = harness(&format!("{PLAIN}<input id=t value=ab>{LOG}"));
    // An event of a script is not trusted, and it starts no composition.
    assert_eq!(eval(&mut h, "t.focus(); const e = new CompositionEvent('compositionstart', { data: 'x', bubbles: true }); t.dispatchEvent(e); [e.isTrusted, t.value].join()"), "false,ab");
    compose(&mut h, "n");
    assert_eq!(log(&mut h).len(), 7);
    // The events of the user are trusted.
    eval(&mut h, "var trusted = []; t.addEventListener('compositionend', (e) => trusted.push(e.isTrusted)); 0");
    h.page.handle_event(InputEvent::CompositionEnd);
    assert_eq!(eval(&mut h, "trusted.join()"), "true");
}
