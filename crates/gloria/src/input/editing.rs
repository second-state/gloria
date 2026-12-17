//! The edit operations of the page on its text controls: text from the keyboard, the composition of an input
//! method, the keys that move the caret, the selection by the pointer, the clipboard, and the paint of the text.

use super::edit::{self, Buffer};
use super::text::{self, TextLayout, TextPaint, TextSource};
use super::{history, text_control_kind, BoxGeom, Composition, Drag, TextInputKind};
use crate::dom::{DomTree, NodeId, Pseudo};
use crate::forms;
use crate::geom::Rect;
use crate::page::{Key, Modifiers, Page};
use crate::paint::DisplayItem;
use crate::style::CaretShape;
use std::collections::HashMap;

/// The shown text of a composition. A password field shows a bullet for each character.
fn shown_preedit(c: &Composition, mask: bool) -> (String, usize) {
    if mask {
        let cursor = c.text[..edit::floor_boundary(&c.text, c.cursor)].chars().count() * '\u{2022}'.len_utf8();
        (c.text.chars().map(|_| '\u{2022}').collect(), cursor)
    } else {
        (c.text.clone(), edit::floor_boundary(&c.text, c.cursor))
    }
}

/// The clipboard of the page: the clipboard of the host, or the text and the HTML that the page keeps itself.
#[derive(Default)]
pub(crate) struct PageClipboard {
    pub host: Option<Box<dyn crate::host::Clipboard>>,
    own: (String, String),
}

impl PageClipboard {
    pub fn write_text(&mut self, text: &str) {
        match &mut self.host {
            Some(c) => c.write_text(text),
            None => self.own = (text.to_string(), String::new()),
        }
    }

    pub fn write_html(&mut self, html: &str) {
        match &mut self.host {
            Some(c) => c.write_html(html),
            None => self.own.1 = html.to_string(),
        }
    }

    pub fn read_text(&mut self) -> Option<String> {
        match &mut self.host {
            Some(c) => c.read_text(),
            None => Some(self.own.0.clone()).filter(|t| !t.is_empty()),
        }
    }

    pub fn read_html(&mut self) -> Option<String> {
        match &mut self.host {
            Some(c) => c.read_html(),
            None => Some(self.own.1.clone()).filter(|t| !t.is_empty()),
        }
    }
}

impl Page {
    /// The lines of the text of a text control, and the offset of the caret in the shown text.
    pub(crate) fn text_layout(&mut self, n: NodeId, geom: &BoxGeom) -> Option<(TextLayout, usize)> {
        let kind = text_control_kind(&self.dom, n)?;
        let style = self.dom.style(n)?.clone();
        let value = self.dom.control_value(n);
        let (_, focus) = self.dom.selection(n);
        let focus = edit::floor_boundary(&value, focus);
        let mask = kind == TextInputKind::Password || style.inherited.text.security != crate::style::TextSecurity::None;
        let preedit = self.input.composition.as_ref().filter(|c| c.node == n).map(|c| shown_preedit(c, mask));
        let content = geom.content();
        let source = TextSource {
            value: &value,
            mask,
            multiline: kind == TextInputKind::Multiline,
            preedit: preedit.as_ref().map(|(text, _)| (focus, text.as_str())),
        };
        let layout = TextLayout::new(self.c.hosts.text.get_mut().as_mut(), &style, &source, content.width, content.height);
        let caret = match (layout.preedit, &preedit) {
            (Some((start, _)), Some((_, cursor))) => start + cursor,
            _ => layout.to_display(focus),
        };
        Some((layout, caret))
    }

    /// The caret of a text control in the viewport.
    pub(crate) fn caret_rect(&mut self, n: NodeId) -> Option<Rect> {
        self.place_in_control(n, None)
    }

    /// The place of a byte offset of the value of a text control, as the rectangle of a caret. `None` is the caret.
    pub(super) fn place_in_control(&mut self, n: NodeId, offset: Option<usize>) -> Option<Rect> {
        let geom = self.box_of(n)?;
        let (layout, caret) = self.text_layout(n, &geom)?;
        let at = offset.map_or(caret, |o| layout.to_display(o));
        let (line, x) = layout.place(self.c.hosts.text.get_mut().as_mut(), at);
        let scroll = self.dom.scroll_offset(n);
        let content = geom.content();
        Some(Rect::new(content.x + x - scroll.x, content.y + layout.lines[line].y - scroll.y, 1.0, layout.line_height))
    }

    fn buffer(&self, n: NodeId) -> Buffer {
        let (anchor, focus) = self.dom.selection(n);
        Buffer::new(self.dom.control_value(n), anchor, focus)
    }

    /// Writes a buffer back to its control. `changed` tells whether the text is different.
    fn store(&mut self, n: NodeId, buffer: &Buffer, changed: bool) {
        self.store_with(n, buffer, changed, true);
    }

    /// The same. With `fire` false, the caller dispatches the `input` event.
    fn store_with(&mut self, n: NodeId, buffer: &Buffer, changed: bool, fire: bool) {
        let input_type = self.input.input_type.take().unwrap_or("insertText");
        let (anchor, focus) = self.dom.selection(n);
        if changed {
            // The history gets the state before the edit. A page has the histories of a limited number of controls.
            let before = history::State { text: self.dom.control_value(n), anchor, focus };
            if !self.input.histories.contains_key(&n) && self.input.histories.len() >= history::MAX_CONTROLS {
                let other = self.input.histories.keys().next().copied();
                if let Some(other) = other {
                    self.input.histories.remove(&other);
                }
            }
            self.input.histories.entry(n).or_default().record(before, &buffer.text, input_type);
            self.dom.set_control_value(n, &buffer.text);
        } else if (anchor, focus) != (buffer.anchor, buffer.focus) {
            if let Some(history) = self.input.histories.get_mut(&n) {
                history.end_group();
            }
        }
        self.dom.set_selection(n, buffer.anchor, buffer.focus);
        self.dom.set_selection_direction(n, match buffer.anchor.cmp(&buffer.focus) { std::cmp::Ordering::Equal => 0, std::cmp::Ordering::Less => 1, std::cmp::Ordering::Greater => 2 });
        self.input.column = None;
        self.input.reveal_caret = true;
        self.input.blink_start = self.c.hosts.clock.now();
        self.c.paint_dirty = true;
        if changed && fire {
            self.dispatch_event(n, crate::page::DomEvent::input("input", None, input_type, false));
        }
    }

    // ---- The events of a composition (UI Events, section 3.8.5 and section 3.7.x of Input Events) ----

    /// The element that gets the text of the input method: the text control with the focus, or the editing host.
    fn ime_target(&self) -> Option<NodeId> {
        self.editable_focus().or_else(|| self.editing_focus())
    }

    /// The key events of text without a key (`key` is `Process`, and `keyCode` is 229).
    fn process_key(&mut self, kind: &str, composing: bool) {
        if let Some(t) = self.key_target() {
            let key = Key::Other("Process".to_string());
            let event = crate::page::DomEvent::keyboard(kind, &key, Modifiers::default()).with("isComposing", crate::page::EventField::Bool(composing));
            self.dispatch_event(t, event);
        }
    }

    fn composition_event(&mut self, target: NodeId, kind: &str, data: &str) -> bool {
        let event = crate::page::DomEvent::new(kind, true, kind == "compositionstart")
            .interface("CompositionEvent")
            .with("composed", crate::page::EventField::Bool(true))
            .with("data", crate::page::EventField::Text(data.to_string()));
        self.dispatch_event(target, event)
    }

    /// An `input` or a `beforeinput` event of a composition at a text control. A listener cannot cancel it.
    fn composing_input(&mut self, target: NodeId, kind: &str, input_type: &str, data: Option<&str>) {
        let event = crate::page::DomEvent::input(kind, data, input_type, false).with("isComposing", crate::page::EventField::Bool(true));
        self.dispatch_event(target, event);
    }

    /// The work of `InputEvent::Composition`: the events of the composition and its default action. The order
    /// is `keydown`, `compositionstart` (for the first text), `beforeinput`, `compositionupdate`, the change,
    /// `input`, `keyup`.
    pub(crate) fn compose(&mut self, text: &str, cursor: usize) {
        if text.is_empty() {
            self.finish_composition(None);
            return;
        }
        // A session whose element lost the focus ends first.
        if self.input.ime.as_ref().is_some_and(|i| self.ime_target() != Some(i.target)) {
            self.finish_composition(None);
        }
        let keys = !self.input.key_down;
        let active = self.input.ime.is_some();
        if keys {
            self.process_key("keydown", active);
        }
        if !active {
            if let Some(target) = self.ime_target() {
                let selected = self.selected_text_local();
                // A listener that cancels the event ends the composition (UI Events, section 3.8.5.1).
                if self.composition_event(target, "compositionstart", &selected) && self.ime_target() == Some(target) {
                    self.input.ime = Some(super::Ime { target, data: String::new() });
                }
            }
        }
        if let Some(target) = self.input.ime.as_ref().map(|i| i.target) {
            if self.editable_focus() == Some(target) {
                self.composing_input(target, "beforeinput", "insertCompositionText", Some(text));
                self.composition_event(target, "compositionupdate", text);
                if self.editable_focus() == Some(target) {
                    self.show_composition(text, cursor);
                }
                self.composing_input(target, "input", "insertCompositionText", Some(text));
            } else {
                self.rich_set_composition(text, cursor);
            }
            if let Some(ime) = &mut self.input.ime {
                ime.data = text.to_string();
            }
        }
        if keys {
            self.process_key("keyup", self.input.ime.is_some());
        }
    }

    /// True while a composition session is open.
    pub(crate) fn composing(&self) -> bool {
        self.input.ime.is_some()
    }

    /// The end of a composition session: with the text that the user accepted (`InputEvent::Text` in a
    /// session), or without text (`InputEvent::CompositionEnd`, a key, a move of the focus). The order is
    /// `keydown`, `beforeinput`, `compositionupdate` (if the text is new), the change, `input`,
    /// `compositionend`, `keyup`.
    pub(crate) fn finish_composition(&mut self, commit: Option<&str>) {
        self.finish_composition_with(commit, !self.input.key_down);
    }

    /// The same. `keys` is false if the host sent the key of the input: then the page makes no key events.
    pub(crate) fn finish_composition_with(&mut self, commit: Option<&str>, keys: bool) {
        let Some(ime) = self.input.ime.take() else {
            self.drop_composition();
            return;
        };
        let target = ime.target;
        if keys {
            self.process_key("keydown", true);
        }
        let data = commit.unwrap_or("");
        let new = data != ime.data;
        if self.ime_target() != Some(target) {
            // The element lost the focus: the text of the composition goes away.
            self.drop_composition();
        } else if self.editable_focus() == Some(target) {
            let input_type = if commit.is_some() { "insertCompositionText" } else { "deleteCompositionText" };
            self.composing_input(target, "beforeinput", input_type, commit);
            if new {
                self.composition_event(target, "compositionupdate", data);
            }
            if self.input.composition.take().is_some() {
                self.input.reveal_caret = true;
                self.c.paint_dirty = true;
            }
            if let (Some(text), true) = (commit, self.editable_focus() == Some(target)) {
                let mut buffer = self.buffer(target);
                let changed = buffer.insert(text, self.is_multiline(target), self.max_length(target));
                self.input.input_type = Some("insertCompositionText");
                self.store_with(target, &buffer, changed, false);
            }
            self.composing_input(target, "input", input_type, commit);
        } else {
            match commit {
                Some(text) => self.rich_commit_composition(text, new),
                None => self.rich_end_composition(),
            };
        }
        // The next composition is another step of the history.
        self.dom.document_data_mut().edits.end_group();
        if self.dom.is_connected(target) {
            self.composition_event(target, "compositionend", data);
        }
        if keys {
            self.process_key("keyup", false);
        }
    }

    /// Takes back the last edit of the text control with the focus. Returns false if no text control that the
    /// user can change has the focus, or if its history has no edit.
    pub fn undo(&mut self) -> bool {
        self.in_key_frame(|page| page.history_step(false))
    }

    /// Does again the edit that `undo` took back last.
    pub fn redo(&mut self) -> bool {
        self.in_key_frame(|page| page.history_step(true))
    }

    fn history_step(&mut self, redo: bool) -> bool {
        let Some(n) = self.editable_focus() else { return self.rich_history(redo) };
        self.input.composition = None;
        let (anchor, focus) = self.dom.selection(n);
        let now = history::State { text: self.dom.control_value(n), anchor, focus };
        let Some(state) = self.input.histories.get_mut(&n).and_then(|h| h.step(now, redo)) else { return false };
        self.dom.set_control_value(n, &state.text);
        self.dom.set_selection(n, state.anchor.min(state.text.len()), state.focus.min(state.text.len()));
        self.input.column = None;
        self.input.reveal_caret = true;
        self.input.blink_start = self.c.hosts.clock.now();
        self.c.paint_dirty = true;
        self.dispatch_event(n, crate::page::DomEvent::input("input", None, if redo { "historyRedo" } else { "historyUndo" }, false));
        true
    }

    fn max_length(&self, n: NodeId) -> Option<usize> {
        crate::microsyntax::parse_non_negative_integer(self.dom.attr(n, "maxlength")?).map(|v| v as usize)
    }

    fn is_multiline(&self, n: NodeId) -> bool {
        text_control_kind(&self.dom, n) == Some(TextInputKind::Multiline)
    }

    /// The default action of committed text: the text replaces the selection of the text control with the focus.
    /// Text that comes after a composition replaces the composition.
    pub fn insert_text(&mut self, text: &str) {
        if self.composing() {
            self.finish_composition(Some(text));
            return;
        }
        let Some(n) = self.editable_focus() else {
            self.rich_insert_text(text);
            return;
        };
        self.input.composition = None;
        let mut buffer = self.buffer(n);
        let start = buffer.anchor.min(buffer.focus);
        let changed = buffer.insert(text, self.is_multiline(n), self.max_length(n));
        let input_type = self.input.input_type.unwrap_or("insertText");
        self.store_with(n, &buffer, changed, false);
        if changed {
            // The text that came into the control: `maxlength` can cut the text of the user.
            let event = crate::page::DomEvent::input("input", buffer.text.get(start..buffer.focus), input_type, false);
            self.dispatch_event(n, event);
        }
    }

    /// Replaces the selection of a text control with text that the user dropped on it. The dropped text is the new
    /// selection.
    pub(crate) fn insert_dropped_text(&mut self, n: NodeId, text: &str) {
        let mut buffer = self.buffer(n);
        let start = buffer.anchor.min(buffer.focus);
        let changed = buffer.insert(text, self.is_multiline(n), self.max_length(n));
        buffer.anchor = start;
        self.input.input_type = Some("insertFromDrop");
        self.store_with(n, &buffer, changed, false);
        if changed {
            self.dispatch_event(n, crate::page::DomEvent::input("input", Some(text), "insertFromDrop", false));
        }
    }

    /// The text that the input method composes now, with the events of a composition (`compose`). The text
    /// shows at the caret with a line under it. In a text control it is not in the value; in an editing host it
    /// is in the document. `cursor` is the byte offset of the caret in the text. An empty text ends the
    /// composition.
    pub fn set_composition(&mut self, text: &str, cursor: usize) {
        self.compose(text, cursor);
    }

    /// The end of a composition without text, with its events (`finish_composition`).
    pub fn end_composition(&mut self) {
        self.finish_composition(None);
    }

    /// Shows the text of a composition in the text control with the focus. The caller dispatches the events.
    fn show_composition(&mut self, text: &str, cursor: usize) {
        let Some(n) = self.editable_focus() else { return };
        if self.input.composition.is_none() {
            // The composition replaces the selection.
            let mut buffer = self.buffer(n);
            let changed = buffer.delete_selection();
            self.input.input_type = Some("insertCompositionText");
            self.store_with(n, &buffer, changed, false);
        }
        self.input.composition = Some(Composition { node: n, text: text.to_string(), cursor: cursor.min(text.len()) });
        self.input.reveal_caret = true;
        self.input.blink_start = self.c.hosts.clock.now();
        self.c.paint_dirty = true;
    }

    /// Removes the text of a composition without events of a composition.
    fn drop_composition(&mut self) {
        self.rich_end_composition();
        if self.input.composition.take().is_some() {
            self.input.reveal_caret = true;
            self.c.paint_dirty = true;
        }
    }

    pub(crate) fn write_clipboard(&mut self, text: &str) {
        self.c.clipboard.write_text(text);
    }

    pub(crate) fn read_clipboard(&mut self) -> Option<String> {
        self.c.clipboard.read_text()
    }

    /// Gives the HTML of a copy to the clipboard. `write_clipboard` comes first.
    pub(crate) fn write_clipboard_html(&mut self, html: &str) {
        self.c.clipboard.write_html(html);
    }

    pub(crate) fn read_clipboard_html(&mut self) -> Option<String> {
        self.c.clipboard.read_html()
    }

    /// Copies the selection of the text control with the focus. A password field does not give its text.
    pub(crate) fn copy_control(&mut self) -> bool {
        let Some(n) = self.dom.document_data().focus.filter(|n| text_control_kind(&self.dom, *n).is_some_and(|k| k != TextInputKind::Password)) else {
            return false;
        };
        let buffer = self.buffer(n);
        if !buffer.has_selection() {
            return false;
        }
        let text = buffer.selected_text().to_string();
        self.write_clipboard(&text);
        true
    }

    /// Copies the selection, then removes it from the value.
    pub(crate) fn cut_control(&mut self) -> bool {
        let Some(n) = self.editable_focus() else { return false };
        if !self.copy_control() {
            return false;
        }
        let mut buffer = self.buffer(n);
        let changed = buffer.delete_selection();
        self.input.input_type = Some("deleteByCut");
        self.store(n, &buffer, changed);
        true
    }

    /// Replaces the selection of the text control with the focus with text of the clipboard.
    pub(crate) fn paste_control(&mut self, text: Option<String>) -> bool {
        if self.editable_focus().is_none() {
            return false;
        }
        match text {
            Some(text) => {
                self.input.input_type = Some("insertFromPaste");
                self.insert_text(&text);
                true
            }
            None => false,
        }
    }

    /// Replaces the selection of the text control or of the editing host with the focus with text that is not
    /// typed text: the word of a spelling correction or of a suggestion of the keyboard. The input events have
    /// the type `insertReplacementText`. Returns false if no element takes the text.
    pub fn replace_text(&mut self, text: &str) -> bool {
        self.in_key_frame(|page| {
            if page.composing() {
                page.finish_composition(None);
            }
            if let Some(n) = page.editable_focus() {
                let event = crate::page::DomEvent::input("beforeinput", Some(text), "insertReplacementText", true);
                if !page.dispatch_event(n, event) || page.editable_focus() != Some(n) {
                    return false;
                }
                page.input.input_type = Some("insertReplacementText");
                page.insert_text(text);
                return true;
            }
            page.editing_focus().is_some() && page.rich_edit(crate::js::editing::Edit::Text(text.to_string()), "insertReplacementText")
        })
    }

    /// Selects all the text of the text control with the focus.
    pub(crate) fn select_all_control(&mut self) -> bool {
        let Some(n) = self.dom.document_data().focus.filter(|n| text_control_kind(&self.dom, *n).is_some()) else { return false };
        let mut buffer = self.buffer(n);
        buffer.select_all();
        self.store(n, &buffer, false);
        true
    }

    /// Sets the selection of a text control: the anchor and the focus, as byte offsets in the value.
    /// An input method of the host uses this function to move the caret.
    pub fn set_text_selection(&mut self, n: NodeId, anchor: usize, focus: usize) {
        if text_control_kind(&self.dom, n).is_some() {
            let buffer = Buffer::new(self.dom.control_value(n), anchor, focus);
            self.store(n, &buffer, false);
        }
    }

    /// Moves the caret by lines. Returns the new offset in the value.
    fn vertical_move(&mut self, n: NodeId, from: usize, lines: i32) -> usize {
        let length = self.dom.control_value(n).len();
        let edge = if lines < 0 { 0 } else { length };
        if !self.is_multiline(n) {
            return edge;
        }
        let Some(geom) = self.box_of(n) else { return edge };
        let Some((layout, _)) = self.text_layout(n, &geom) else { return edge };
        let host = self.c.hosts.text.get_mut().as_mut();
        let column = match self.input.column {
            Some(x) => x,
            None => layout.place(host, layout.to_display(from)).1,
        };
        let mut at = from;
        for _ in 0..lines.abs() {
            match layout.vertical(host, at, lines.signum(), column) {
                Some(next) => at = next,
                None => {
                    at = edge;
                    break;
                }
            }
        }
        self.input.column = Some(column);
        at
    }

    /// The default action of a key for a text control. Returns true if the control used the key.
    pub(crate) fn text_key(&mut self, n: NodeId, key: &Key, m: Modifiers) -> bool {
        let editable = !self.dom.has_attr(n, "readonly");
        let multiline = self.is_multiline(n);
        let command = m.ctrl || m.meta;
        let word = m.ctrl || m.alt;
        let mut buffer = self.buffer(n);
        let mut changed = false;
        // A key ends the composition: the host sends the text that the user accepted before the key.
        self.input.composition = None;
        match key {
            Key::ArrowLeft => {
                let to = buffer.left(word, m.shift);
                buffer.move_to(to, m.shift);
            }
            Key::ArrowRight => {
                let to = buffer.right(word, m.shift);
                buffer.move_to(to, m.shift);
            }
            Key::ArrowUp | Key::ArrowDown | Key::PageUp | Key::PageDown => {
                if matches!(key, Key::PageUp | Key::PageDown) && !multiline {
                    return false;
                }
                let lines = match key {
                    Key::ArrowUp => -1,
                    Key::ArrowDown => 1,
                    _ => {
                        let page = self
                            .box_of(n)
                            .zip(self.dom.style(n).map(|s| s.font_size))
                            .map_or(4, |(g, size)| ((g.content().height / (size * 1.2)).floor() as i32).max(1));
                        if *key == Key::PageUp {
                            -page
                        } else {
                            page
                        }
                    }
                };
                let to = self.vertical_move(n, buffer.focus, lines);
                buffer.move_to(to, m.shift);
                let column = self.input.column;
                self.store(n, &buffer, false);
                self.input.column = column;
                return true;
            }
            Key::Home | Key::End => {
                let length = buffer.text.len();
                let (start, end) = if multiline && !command {
                    self.box_of(n)
                        .and_then(|geom| self.text_layout(n, &geom))
                        .map_or((0, length), |(layout, _)| layout.line_range(buffer.focus))
                } else {
                    (0, length)
                };
                buffer.move_to(if *key == Key::Home { start } else { end }, m.shift);
            }
            Key::Backspace if editable => {
                changed = buffer.delete_backward(word);
                self.input.input_type = Some(if word { "deleteWordBackward" } else { "deleteContentBackward" });
            }
            Key::Delete if editable => {
                changed = buffer.delete_forward(word);
                self.input.input_type = Some(if word { "deleteWordForward" } else { "deleteContentForward" });
            }
            Key::Enter => {
                if multiline {
                    if editable {
                        changed = buffer.insert("\n", true, self.max_length(n));
                        self.input.input_type = Some("insertLineBreak");
                    }
                } else {
                    self.implicit_submission(n);
                    return true;
                }
            }
            Key::Character(c) if command => {
                return match c.to_ascii_lowercase() {
                    'a' => self.select_all(),
                    'c' => self.copy(),
                    'x' => self.cut(),
                    'v' => self.paste(),
                    // The keys of undo and redo do no other thing in a text control.
                    'z' | 'y' => {
                        if c.eq_ignore_ascii_case(&'y') || m.shift {
                            self.redo();
                        } else {
                            self.undo();
                        }
                        true
                    }
                    _ => false,
                };
            }
            // The text of these keys comes as committed text. The page does not scroll for them.
            Key::Character(_) | Key::Space | Key::Backspace | Key::Delete => {}
            _ => return false,
        }
        self.store(n, &buffer, changed);
        true
    }

    /// The offset in the value of a text control at a point of the viewport.
    pub(crate) fn text_offset_at(&mut self, n: NodeId, x: f32, y: f32) -> Option<usize> {
        let geom = self.box_of(n)?;
        let (layout, _) = self.text_layout(n, &geom)?;
        let scroll = self.dom.scroll_offset(n);
        let content = geom.content();
        Some(layout.value_at(self.c.hosts.text.get_mut().as_mut(), x - content.x + scroll.x, y - content.y + scroll.y))
    }

    /// Starts a selection with the pointer: one press puts the caret, two select a word, three select all.
    pub(crate) fn begin_selection(&mut self, n: NodeId, x: f32, y: f32, count: u32) {
        self.input.composition = None;
        let Some(at) = self.text_offset_at(n, x, y) else { return };
        let mut buffer = self.buffer(n);
        let (start, end) = match count {
            1 => (at, at),
            2 => edit::word_range(&buffer.text, at),
            _ => (0, buffer.text.len()),
        };
        buffer.anchor = start;
        buffer.focus = end;
        self.store(n, &buffer, false);
        self.input.drag = Some(Drag { node: n, start, end });
    }

    /// Moves the end of the selection to the pointer.
    pub(crate) fn drag_selection(&mut self, x: f32, y: f32) {
        let Some((n, start, end)) = self.input.drag.as_ref().map(|d| (d.node, d.start, d.end)) else { return };
        let Some(at) = self.text_offset_at(n, x, y) else { return };
        let mut buffer = self.buffer(n);
        if at < start {
            buffer.anchor = end;
            buffer.focus = at;
        } else {
            buffer.anchor = start;
            buffer.focus = at.max(end);
        }
        self.store(n, &buffer, false);
    }

    /// Removes the selection of a text control that a drop moves. Returns true if the text changed.
    pub(crate) fn delete_dragged_text(&mut self, n: NodeId) -> bool {
        let mut buffer = self.buffer(n);
        let changed = buffer.delete_selection();
        self.input.input_type = Some("deleteByDrag");
        self.store(n, &buffer, changed);
        changed
    }

    /// Makes the display items of the text controls in `controls`: the selection, the text or the placeholder, the line under
    /// a composition, and the caret. The coordinates are relative to the content box of each control. The control gets the
    /// range of its scroll offset (`Core::text_ranges`), and its offset goes into the range or to the caret.
    pub(crate) fn paint_text_controls(&mut self, controls: &[NodeId], boxes: &HashMap<NodeId, BoxGeom>) -> HashMap<NodeId, Vec<DisplayItem>> {
        let mut out = HashMap::new();
        self.c.text_ranges.clear();
        for &n in controls {
            let Some(kind) = text_control_kind(&self.dom, n) else { continue };
            let Some(geom) = boxes.get(&n).copied() else { continue };
            let Some(style) = self.dom.style(n).cloned() else { continue };
            let content = geom.content();
            let focused = self.dom.document_data().focus == Some(n);
            let composing = self.input.composition.as_ref().is_some_and(|c| c.node == n);
            let value = self.dom.control_value(n);
            let marks: Vec<_> = match self.c.find_marks(&self.dom) {
                Some((all, active)) => all.controls.get(&n).into_iter().flatten().map(|m| (m.0 as usize, m.1 as usize, active == Some(m.2))).collect(),
                None => Vec::new(),
            };
            let mut items = Vec::new();
            let view = (content.width, content.height);
            let old = self.dom.scroll_offset(n);
            let mut range = None;
            if value.is_empty() && !composing {
                if let Some(placeholder) = self.dom.attr(n, "placeholder").filter(|p| !p.is_empty()) {
                    let source = TextSource { value: placeholder, mask: false, multiline: kind == TextInputKind::Multiline, preedit: None };
                    let host = self.c.hosts.text.get_mut().as_mut();
                    // The style of `::placeholder` gives the color and the font of the placeholder.
                    let own = self.dom.pseudo_style(n, Pseudo::Placeholder).cloned();
                    let layout = TextLayout::new(host, own.as_ref().unwrap_or(&style), &source, content.width, content.height);
                    let limits = text::control_range(&layout, &style, &content, &geom.padding);
                    range = Some(limits);
                    let paint = TextPaint {
                        color: match &own {
                            Some(own) => own.glyph_color(),
                            None if style.inherited.text_fill_color == crate::css::values::CssColor::Current => text::PLACEHOLDER,
                            None => style.glyph_color(),
                        },
                        selection: None,
                        caret: None,
                        caret_color: style.caret_color(),
                        caret_shape: CaretShape::Auto,
                        focused: false,
                        selection_background: None,
                        selection_color: None,
                        scroll: limits.clamp(old),
                        width: content.width,
                        height: content.height,
                    };
                    text::paint(host, &layout, &paint, &mut items);
                    text::paint_marks(host, &layout, &paint, &marks, style.inherited.dark, &mut items);
                }
            }
            let Some((layout, caret)) = self.text_layout(n, &geom) else { continue };
            let host = self.c.hosts.text.get_mut().as_mut();
            let (line, x) = layout.place(host, caret);
            let reveal = (focused && self.input.reveal_caret).then_some((x, layout.lines[line].y));
            let range = range.unwrap_or_else(|| text::control_range(&layout, &style, &content, &geom.padding));
            let scroll = text::clamp_scroll(old, &range, view, reveal, layout.line_height);
            self.c.text_ranges.insert(n, range);
            self.c.scroll_node(&mut self.dom, n, scroll);
            let host = self.c.hosts.text.get_mut().as_mut();
            let (anchor, focus) = self.dom.selection(n);
            let (start, end) = (anchor.min(focus).min(value.len()), anchor.max(focus).min(value.len()));
            let has_selection = start != end && !composing;
            let editable = !self.dom.has_attr(n, "readonly") && !forms::is_disabled(&self.dom, n);
            let selection = self.dom.pseudo_style(n, Pseudo::Selection);
            let paint = TextPaint {
                selection_background: selection.map(|s| s.background_color.resolve(s.color)).filter(|c| !c.is_transparent()),
                selection_color: selection.map(|s| s.color).filter(|c| *c != style.color),
                color: style.glyph_color(),
                // A control without the focus keeps its selection and does not show it, as other browsers do.
                selection: (has_selection && focused).then(|| (layout.to_display(start), layout.to_display(end))),
                caret: (focused && editable && !has_selection && self.input.caret_on).then_some(caret),
                caret_color: style.caret_color(),
                caret_shape: style.inherited.text.caret_shape,
                focused,
                scroll,
                width: content.width,
                height: content.height,
            };
            text::paint(host, &layout, &paint, &mut items);
            if !value.is_empty() && !composing {
                text::paint_marks(host, &layout, &paint, &marks, style.inherited.dark, &mut items);
            }
            out.insert(n, items);
        }
        // The caret of an editing host comes into view after the layout (`input_after_update`).
        self.input.reveal_caret &= self.editing_focus().is_some();
        // This paint has the new offsets.
        self.c.paint_dirty = false;
        out
    }
}
