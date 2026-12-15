//! The edit operations of the page on its text controls: text from the keyboard, the composition of an input
//! method, the keys that move the caret, the selection by the pointer, the clipboard, and the paint of the text.

use super::edit::{self, Buffer};
use super::text::{self, TextLayout, TextPaint, TextSource};
use super::{history, text_control_kind, BoxGeom, Composition, Drag, TextInputKind};
use crate::dom::{DomTree, NodeId, Pseudo};
use crate::forms;
use crate::geom::{Point, Rect};
use crate::page::{Key, Modifiers, Page};
use crate::paint::DisplayItem;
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

impl Page {
    /// The lines of the text of a text control, and the offset of the caret in the shown text.
    pub(crate) fn text_layout(&mut self, n: NodeId, geom: &BoxGeom) -> Option<(TextLayout, usize)> {
        let kind = text_control_kind(&self.dom, n)?;
        let style = self.dom.style(n)?.clone();
        let value = self.dom.control_value(n);
        let (_, focus) = self.dom.selection(n);
        let focus = edit::floor_boundary(&value, focus);
        let mask = kind == TextInputKind::Password;
        let preedit = self.input.composition.as_ref().filter(|c| c.node == n).map(|c| shown_preedit(c, mask));
        let content = geom.content();
        let source = TextSource {
            value: &value,
            mask,
            multiline: kind == TextInputKind::Multiline,
            preedit: preedit.as_ref().map(|(text, _)| (focus, text.as_str())),
        };
        let layout = TextLayout::new(self.c.hosts.text.as_mut(), &style, &source, content.width, content.height);
        let caret = match (layout.preedit, &preedit) {
            (Some((start, _)), Some((_, cursor))) => start + cursor,
            _ => layout.to_display(focus),
        };
        Some((layout, caret))
    }

    /// The caret of a text control in the viewport.
    pub(crate) fn caret_rect(&mut self, n: NodeId) -> Option<Rect> {
        let geom = self.box_of(n)?;
        let (layout, caret) = self.text_layout(n, &geom)?;
        let (line, x) = layout.place(self.c.hosts.text.as_mut(), caret);
        let scroll = self.input.scrolls.get(&n).copied().unwrap_or_default();
        let content = geom.content();
        Some(Rect::new(content.x + x - scroll.x, content.y + layout.lines[line].y - scroll.y, 1.0, layout.line_height))
    }

    fn buffer(&self, n: NodeId) -> Buffer {
        let (anchor, focus) = self.dom.selection(n);
        Buffer::new(self.dom.control_value(n), anchor, focus)
    }

    /// Writes a buffer back to its control. `changed` tells whether the text is different.
    fn store(&mut self, n: NodeId, buffer: &Buffer, changed: bool) {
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
        self.input.column = None;
        self.input.reveal_caret = true;
        self.input.blink_start = self.c.hosts.clock.now();
        self.c.paint_dirty = true;
        if changed {
            self.dispatch_event(n, crate::page::DomEvent::input("input", None, input_type, false));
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
        let Some(n) = self.editable_focus() else {
            self.rich_insert_text(text);
            return;
        };
        self.input.composition = None;
        let mut buffer = self.buffer(n);
        let changed = buffer.insert(text, self.is_multiline(n), self.max_length(n));
        self.store(n, &buffer, changed);
    }

    /// The default action of a composition event: the text of the input method shows at the caret with a line
    /// under it. It is not in the value. `cursor` is the byte offset of the caret in the text. An empty text ends
    /// the composition.
    pub fn set_composition(&mut self, text: &str, cursor: usize) {
        let Some(n) = self.editable_focus() else {
            self.rich_set_composition(text, cursor);
            return;
        };
        if text.is_empty() {
            self.end_composition();
            return;
        }
        if self.input.composition.is_none() {
            // The composition replaces the selection.
            let mut buffer = self.buffer(n);
            let changed = buffer.delete_selection();
            self.store(n, &buffer, changed);
        }
        self.input.composition = Some(Composition { node: n, text: text.to_string(), cursor: cursor.min(text.len()) });
        self.input.reveal_caret = true;
        self.input.blink_start = self.c.hosts.clock.now();
        self.c.paint_dirty = true;
    }

    /// The default action of the end of a composition: the text of the composition goes away. The input method
    /// sends the text that the user accepted as committed text.
    pub fn end_composition(&mut self) {
        self.rich_end_composition();
        if self.input.composition.take().is_some() {
            self.input.reveal_caret = true;
            self.c.paint_dirty = true;
        }
    }

    pub(crate) fn write_clipboard(&mut self, text: &str) {
        match &mut self.input.clipboard {
            Some(c) => c.write_text(text),
            None => self.input.own_clipboard = (text.to_string(), String::new()),
        }
    }

    pub(crate) fn read_clipboard(&mut self) -> Option<String> {
        match &mut self.input.clipboard {
            Some(c) => c.read_text(),
            None => Some(self.input.own_clipboard.0.clone()).filter(|t| !t.is_empty()),
        }
    }

    /// Gives the HTML of a copy to the clipboard. `write_clipboard` comes first.
    pub(crate) fn write_clipboard_html(&mut self, html: &str) {
        match &mut self.input.clipboard {
            Some(c) => c.write_html(html),
            None => self.input.own_clipboard.1 = html.to_string(),
        }
    }

    pub(crate) fn read_clipboard_html(&mut self) -> Option<String> {
        match &mut self.input.clipboard {
            Some(c) => c.read_html(),
            None => Some(self.input.own_clipboard.1.clone()).filter(|t| !t.is_empty()),
        }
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
        let host = self.c.hosts.text.as_mut();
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
    fn text_offset_at(&mut self, n: NodeId, x: f32, y: f32) -> Option<usize> {
        let geom = self.box_of(n)?;
        let (layout, _) = self.text_layout(n, &geom)?;
        let scroll = self.input.scrolls.get(&n).copied().unwrap_or_default();
        let content = geom.content();
        Some(layout.value_at(self.c.hosts.text.as_mut(), x - content.x + scroll.x, y - content.y + scroll.y))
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

    /// Scrolls the text of the text control at a point. Returns true if the text moved.
    pub(crate) fn wheel_text(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        let Some(n) = self.element_at(x, y).filter(|n| text_control_kind(&self.dom, *n).is_some()) else { return false };
        let Some(geom) = self.box_of(n) else { return false };
        let Some((layout, _)) = self.text_layout(n, &geom) else { return false };
        let content = geom.content();
        let old = self.input.scrolls.get(&n).copied().unwrap_or_default();
        let size = (layout.width(self.c.hosts.text.as_mut()), layout.height());
        let new = text::clamp_scroll(Point::new(old.x + dx, old.y + dy), size, (content.width, content.height), None, layout.line_height);
        if new == old {
            return false;
        }
        self.input.scrolls.insert(n, new);
        self.c.paint_dirty = true;
        true
    }

    /// Makes the display items of all text controls: the selection, the text or the placeholder, the line under
    /// a composition, and the caret. The coordinates are relative to the content box of each control.
    pub(crate) fn paint_text_controls(&mut self) -> HashMap<NodeId, Vec<DisplayItem>> {
        let boxes = self.boxes();
        let mut out = HashMap::new();
        for n in self.dom.composed_descendants(self.dom.document()) {
            let Some(kind) = text_control_kind(&self.dom, n) else { continue };
            let Some(geom) = boxes.get(&n).copied() else { continue };
            let Some(style) = self.dom.style(n).cloned() else { continue };
            let content = geom.content();
            let focused = self.dom.document_data().focus == Some(n);
            let composing = self.input.composition.as_ref().is_some_and(|c| c.node == n);
            let value = self.dom.control_value(n);
            let mut items = Vec::new();
            if value.is_empty() && !composing {
                if let Some(placeholder) = self.dom.attr(n, "placeholder").filter(|p| !p.is_empty()) {
                    let source = TextSource { value: placeholder, mask: false, multiline: kind == TextInputKind::Multiline, preedit: None };
                    let host = self.c.hosts.text.as_mut();
                    // The style of `::placeholder` gives the color and the font of the placeholder.
                    let own = self.dom.pseudo_style(n, Pseudo::Placeholder).cloned();
                    let layout = TextLayout::new(host, own.as_ref().unwrap_or(&style), &source, content.width, content.height);
                    let paint = TextPaint {
                        color: own.as_ref().map_or(text::PLACEHOLDER, |s| s.color),
                        selection: None,
                        caret: None,
                        focused: false,
                        selection_background: None,
                        selection_color: None,
                        scroll: Point::default(),
                        width: content.width,
                        height: content.height,
                    };
                    text::paint(host, &layout, &paint, &mut items);
                }
            }
            let Some((layout, caret)) = self.text_layout(n, &geom) else { continue };
            let host = self.c.hosts.text.as_mut();
            let (line, x) = layout.place(host, caret);
            let reveal = (focused && self.input.reveal_caret).then_some((x, layout.lines[line].y));
            let old = self.input.scrolls.get(&n).copied().unwrap_or_default();
            let size = (layout.width(host), layout.height());
            let scroll = text::clamp_scroll(old, size, (content.width, content.height), reveal, layout.line_height);
            if scroll == Point::default() {
                self.input.scrolls.remove(&n);
            } else {
                self.input.scrolls.insert(n, scroll);
            }
            let (anchor, focus) = self.dom.selection(n);
            let (start, end) = (anchor.min(focus).min(value.len()), anchor.max(focus).min(value.len()));
            let has_selection = start != end && !composing;
            let editable = !self.dom.has_attr(n, "readonly") && !forms::is_disabled(&self.dom, n);
            let selection = self.dom.pseudo_style(n, Pseudo::Selection);
            let paint = TextPaint {
                selection_background: selection.map(|s| s.background_color.resolve(s.color)).filter(|c| !c.is_transparent()),
                selection_color: selection.map(|s| s.color).filter(|c| *c != style.color),
                color: style.color,
                // A control without the focus keeps its selection and does not show it, as other browsers do.
                selection: (has_selection && focused).then(|| (layout.to_display(start), layout.to_display(end))),
                caret: (focused && editable && !has_selection && self.input.caret_on).then_some(caret),
                focused,
                scroll,
                width: content.width,
                height: content.height,
            };
            text::paint(host, &layout, &paint, &mut items);
            out.insert(n, items);
        }
        self.input.reveal_caret = false;
        out
    }
}
