//! The history of the edits of a text control, for undo and redo.
//!
//! An entry is the text and the selection of the control before an edit. The history of one control has a limit
//! for its entries and for its bytes, and the page keeps the histories of a limited number of controls: the
//! text is text of the user and of scripts.

/// The largest number of entries in each of the two lists of a history.
const MAX_ENTRIES: usize = 100;
/// The largest number of bytes of the texts in each of the two lists of a history.
const MAX_BYTES: usize = 1024 * 1024;
/// The largest number of controls with a history.
pub(crate) const MAX_CONTROLS: usize = 16;

/// The text and the selection of a control.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct State {
    pub text: String,
    pub anchor: usize,
    pub focus: usize,
}

#[derive(Default)]
pub(crate) struct History {
    undo: Vec<State>,
    redo: Vec<State>,
    /// The text after the last edit of the history. If the control has another text, a script changed it, and
    /// the history does not apply.
    current: String,
    /// The `inputType` of the last edit, or "" if the next edit starts a group.
    kind: &'static str,
}

fn limit(list: &mut Vec<State>) {
    let mut drop = list.len().saturating_sub(MAX_ENTRIES);
    let mut bytes: usize = list[drop..].iter().map(|s| s.text.len()).sum();
    while drop < list.len() && bytes > MAX_BYTES {
        bytes -= list[drop].text.len();
        drop += 1;
    }
    list.drain(..drop);
}

impl History {
    /// Records an edit: `before` is the state before it, and `text` is the text after it. Edits of one kind
    /// that insert or delete text at the caret, without another action between them, are one group.
    pub fn record(&mut self, before: State, text: &str, kind: &'static str) {
        if self.current != before.text {
            self.undo.clear();
        }
        let grouped = matches!(kind, "insertText" | "deleteContentBackward" | "deleteContentForward");
        if !(grouped && kind == self.kind && before.anchor == before.focus && !self.undo.is_empty()) {
            self.undo.push(before);
            limit(&mut self.undo);
        }
        self.redo.clear();
        self.current = text.to_string();
        self.kind = kind;
    }

    /// The next edit starts a group: the user moved the caret.
    pub fn end_group(&mut self) {
        self.kind = "";
    }

    /// Takes the last edit back (`redo` false) or does it again. `now` is the state of the control. The result is
    /// the state that the control gets, or `None` if the history has no such edit.
    pub fn step(&mut self, now: State, redo: bool) -> Option<State> {
        if self.current != now.text {
            // A script changed the value.
            self.undo.clear();
            self.redo.clear();
            return None;
        }
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let state = from.pop()?;
        to.push(now);
        limit(to);
        self.current = state.text.clone();
        self.kind = "";
        Some(state)
    }
}
