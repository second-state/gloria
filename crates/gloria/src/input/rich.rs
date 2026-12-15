//! The editing of an editing host by the user (`contenteditable`, `designMode`).
//!
//! Each edit is one task: the `beforeinput` event, the change of the tree, and the `input` event
//! (`js::editing::edit`). The changes of the tree are in `editing::commands`.

use super::{EnterKeyHint, TextInputKind, TextInputState};
use crate::dom::{DomTree, Pos};
use crate::geom::Rect;
use crate::editing;
use crate::editing::commands::Format;
use crate::page::{Key, Modifiers, Page};
use crate::js::editing::{Edit, Unit};

/// The text of a composition of the input method in an editing host: it is in a text node of the document.
pub(crate) struct RichComposition {
    /// The text node, and the byte offset of the start of the text.
    pub start: Pos,
    pub text: String,
}

impl Page {
    /// True if the selection of the document is in an editing host that has the focus.
    pub(crate) fn can_edit_selection(&self) -> bool {
        self.editing_focus().is_some()
    }

    /// Does one edit of the user in the editing host with the focus. Returns false if no editing host has it.
    pub(crate) fn rich_edit(&mut self, edit: Edit, input_type: &'static str) -> bool {
        if self.editing_focus().is_none() {
            return false;
        }
        let used = self
            .task(move |vm| {
                let doc = vm.document();
                crate::js::editing::edit(vm, doc, edit, input_type, true, true)
            })
            .unwrap_or(false);
        self.input.column = None;
        self.input.reveal_caret = true;
        self.input.blink_start = self.c.hosts.clock.now();
        self.c.paint_dirty = true;
        used
    }

    /// The range of the composition, if its text is still in the document.
    pub(crate) fn rich_composition_range(&mut self) -> Option<(Pos, Pos)> {
        let c = self.input.rich_composition.as_ref()?;
        let end = Pos::new(c.start.node, c.start.offset + c.text.len());
        let ok = self.dom.is_connected(c.start.node) && self.dom.text(c.start.node).is_some_and(|t| t.get(c.start.offset..end.offset) == Some(c.text.as_str()));
        if !ok {
            self.input.rich_composition = None;
            return None;
        }
        Some((c.start, end))
    }

    /// Committed text of the user for the editing host. Text that comes after a composition replaces it.
    pub(crate) fn rich_insert_text(&mut self, text: &str) -> bool {
        match self.rich_composition_range() {
            Some(range) => {
                self.input.rich_composition = None;
                self.dom.document_data_mut().pinned.push(range.0.node);
                self.rich_edit(Edit::Replace { range, text: text.to_string() }, "insertText")
            }
            None => self.rich_edit(Edit::Text(text.to_string()), "insertText"),
        }
    }

    /// The text of a composition for the editing host: it replaces the selection, or the text of the composition
    /// before it. The text is in the document, and the caret is at `cursor` in it.
    pub(crate) fn rich_set_composition(&mut self, text: &str, cursor: usize) -> bool {
        if self.editing_focus().is_none() {
            return false;
        }
        if text.is_empty() {
            return self.rich_end_composition();
        }
        let range = self.rich_composition_range();
        if let Some(range) = range {
            self.dom.document_data_mut().pinned.push(range.0.node);
        }
        let used = self.rich_edit(Edit::Composition { range, text: text.to_string() }, "insertCompositionText");
        // The caret is after the text now. The text is in one text node if no listener changed the tree.
        self.input.rich_composition = None;
        if let Some((_, end)) = self.dom.doc_selection() {
            let start = Pos::new(end.node, end.offset.saturating_sub(text.len()));
            if self.dom.text(end.node).is_some_and(|t| t.get(start.offset..end.offset) == Some(text)) {
                let mut at = cursor.min(text.len());
                while !text.is_char_boundary(at) {
                    at -= 1;
                }
                let caret = Pos::new(start.node, start.offset + at);
                self.set_user_selection(Some((caret, caret)));
                self.input.rich_composition = Some(RichComposition { start, text: text.to_string() });
            }
        }
        used
    }

    /// The text that the user accepted in a composition session: it replaces the text of the composition, or the
    /// selection. `update` is true if the text is not the text of the last `compositionupdate` event.
    pub(crate) fn rich_commit_composition(&mut self, text: &str, update: bool) -> bool {
        let range = self.rich_composition_range();
        self.input.rich_composition = None;
        if let Some(range) = range {
            self.dom.document_data_mut().pinned.push(range.0.node);
        }
        self.rich_edit(Edit::Commit { range, text: text.to_string(), update }, "insertCompositionText")
    }

    /// The end of a composition in the editing host: the text of the composition goes away. The input method
    /// sends the text that the user accepted as committed text.
    pub(crate) fn rich_end_composition(&mut self) -> bool {
        let Some(range) = self.rich_composition_range() else { return false };
        self.input.rich_composition = None;
        self.dom.document_data_mut().pinned.push(range.0.node);
        self.rich_edit(Edit::Composition { range: Some(range), text: String::new() }, "deleteCompositionText")
    }

    /// The default action of a key in the editing host with the focus: the keys that change the content.
    pub(crate) fn rich_key(&mut self, key: &Key, m: Modifiers) -> bool {
        if self.editing_focus().is_none() {
            return false;
        }
        let collapsed = self.dom.doc_selection().is_some_and(|(a, f)| a == f);
        match key {
            Key::Backspace | Key::Delete => {
                let forward = *key == Key::Delete;
                let unit = if !collapsed {
                    Unit::Char
                } else if m.meta {
                    Unit::Line
                } else if m.ctrl || m.alt {
                    Unit::Word
                } else {
                    Unit::Char
                };
                let input_type = match (unit, forward) {
                    (Unit::Char, false) => "deleteContentBackward",
                    (Unit::Char, true) => "deleteContentForward",
                    (Unit::Word, false) => "deleteWordBackward",
                    (Unit::Word, true) => "deleteWordForward",
                    (Unit::Line, false) => "deleteSoftLineBackward",
                    (Unit::Line, true) => "deleteSoftLineForward",
                };
                self.rich_end_composition();
                self.rich_edit(Edit::Delete { forward, unit }, input_type)
            }
            Key::Enter => {
                self.rich_end_composition();
                if m.shift {
                    self.rich_edit(Edit::LineBreak, "insertLineBreak")
                } else {
                    self.rich_edit(Edit::Paragraph, "insertParagraph")
                }
            }
            Key::Character(c) if (m.ctrl || m.meta) && !m.alt => match c.to_ascii_lowercase() {
                'b' => self.rich_edit(Edit::Format(Format::Bold), Format::Bold.input_type()),
                'i' => self.rich_edit(Edit::Format(Format::Italic), Format::Italic.input_type()),
                'u' => self.rich_edit(Edit::Format(Format::Underline), Format::Underline.input_type()),
                'z' => self.rich_history(m.shift),
                'y' => self.rich_history(true),
                _ => false,
            },
            _ => false,
        }
    }

    /// Takes back the last edit of the editing host with the focus, or does it again. Returns false if the
    /// history has no such edit.
    pub(crate) fn rich_history(&mut self, redo: bool) -> bool {
        if self.editing_focus().is_none() {
            return false;
        }
        self.input.rich_composition = None;
        if !self.task(move |vm| Ok(crate::js::editing::can_step(vm, vm.document(), redo))).unwrap_or(false) {
            return false;
        }
        self.rich_edit(Edit::History { redo }, if redo { "historyRedo" } else { "historyUndo" })
    }

    /// Removes the selected content of the editing host. `input_type` is the type of the input events.
    pub(crate) fn delete_selection_by(&mut self, input_type: &'static str) -> bool {
        if self.dom.doc_selection().is_none_or(|(a, f)| a == f) {
            return false;
        }
        self.rich_edit(Edit::Delete { forward: false, unit: Unit::Char }, input_type)
    }

    /// Puts the data of the clipboard into the editing host with the focus: the HTML if the clipboard has it
    /// and the host takes it, or the text.
    pub(crate) fn paste_into_host(&mut self, text: Option<String>, html: Option<String>) -> bool {
        let Some(host) = self.editing_focus() else { return false };
        match (html.filter(|h| !h.is_empty() && !editing::plaintext_only(&self.dom, host)), text) {
            (Some(html), text) => self.rich_edit(Edit::Html { html, text: text.unwrap_or_default(), clean: true }, "insertFromPaste"),
            (None, Some(text)) => self.rich_edit(Edit::Text(text), "insertFromPaste"),
            (None, None) => false,
        }
    }

    /// The state of the editing host with the focus for the on-screen keyboard of the host. The value is the
    /// text of the editing host as the user sees it.
    pub(crate) fn rich_text_input(&mut self) -> Option<TextInputState> {
        let host = self.editing_focus()?;
        let hint = |name: &str| self.dom.attr(host, name).map(str::to_ascii_lowercase);
        let kind = match hint("inputmode").as_deref() {
            // The page has its own keyboard.
            Some("none") => return None,
            Some("numeric" | "decimal") => TextInputKind::Number,
            Some("tel") => TextInputKind::Tel,
            Some("email") => TextInputKind::Email,
            Some("url") => TextInputKind::Url,
            Some("search") => TextInputKind::Search,
            _ => TextInputKind::Multiline,
        };
        let enter_key_hint = match hint("enterkeyhint").as_deref() {
            Some("done") => EnterKeyHint::Done,
            Some("go") => EnterKeyHint::Go,
            Some("next") => EnterKeyHint::Next,
            Some("previous") => EnterKeyHint::Previous,
            Some("search") => EnterKeyHint::Search,
            Some("send") => EnterKeyHint::Send,
            _ => EnterKeyHint::Enter,
        };
        let scroll = self.c.scroll;
        let rect = self.dom.layout_rect(host)?.translate(-scroll.x, -scroll.y);
        let caret = self.document_caret_rect().unwrap_or(Rect::new(rect.x, rect.y, 1.0, rect.height));
        let dom = &self.dom;
        let (start, end, _) = editing::range(dom)?;
        let first = Pos::new(host, 0);
        let value = editing::text_of(dom, first, Pos::new(host, dom.node_length(host)));
        let last = Pos::new(host, dom.node_length(host));
        // The text before a boundary point and the text after it give its offset in the value. A line break
        // between the two parts is before the point: the point is at the start of a block.
        let offset = |pos: Pos| {
            let low = editing::text_of(dom, first, pos).len().min(value.len());
            let high = value.len().saturating_sub(editing::text_of(dom, pos, last).len()).max(low);
            let breaks = value.get(low..high).map_or(0, |gap| gap.len() - gap.trim_start_matches('\n').len());
            super::edit::floor_boundary(&value, low + breaks)
        };
        let selection = (offset(start), offset(end));
        Some(TextInputState { node: host, rect, caret, kind, enter_key_hint, value, selection })
    }
}
