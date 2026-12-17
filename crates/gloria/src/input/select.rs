//! The selection of the document by the user: the pointer, the keys, the paint, and the clipboard.
//!
//! The selection is in the document (`DomTree::doc_selection`); `window.getSelection()` shows the same state.
//! The functions here change it for the user. The places on the screen come from `crate::editing::geom`.

use super::{edit, text_control_kind, TextInputKind};
use crate::dom::{DomTree, NodeId, Pos, Pseudo};
use crate::editing::{self, geom::Map};
use crate::geom::{Color, Point, Rect};
use crate::page::{DomEvent, Key, Modifiers, Page};
use crate::paint::build::{SelectionPaint, TextMark};
use crate::style::{CaretShape, Direction, UserSelect};
use crate::writing::Mode;
use std::cmp::Ordering;

/// A selection that the pointer makes in the document while the primary button is down.
pub(crate) struct DocDrag {
    /// The range that the selection always has: one place, the word of a double click, or the block of a
    /// triple click.
    pub base: (Pos, Pos),
    /// The number of presses: 1 selects by characters, 2 by words, 3 by blocks.
    pub count: u32,
    /// The element that the selection stays in (`user-select: contain`, an editing host).
    pub root: Option<NodeId>,
}

/// The color above a selected image.
const PIECE: Color = Color { r: 0x33, g: 0x7a, b: 0xd9, a: 0x66 };

impl Page {
    /// The places of the boundary points of the document. The layout must be current.
    pub(crate) fn selection_map(&self) -> Option<Map> {
        self.c.update_sticky(&self.dom);
        let root = self.c.current_fragment(&self.dom)?;
        Some(Map::build(&self.dom, root, self.c.scroll))
    }

    /// Changes the selection of the document for the user.
    pub(crate) fn set_user_selection(&mut self, to: Option<(Pos, Pos)>) {
        if self.dom.set_doc_selection(to) {
            self.input.blink_start = self.c.hosts.clock.now();
            self.c.paint_dirty = true;
        }
    }

    /// The element that contains all of the document for the selection.
    fn selection_root(&self) -> Option<NodeId> {
        self.dom.root_element()
    }

    /// The range of the word at a boundary point.
    fn word_at(&self, pos: Pos) -> (Pos, Pos) {
        match self.dom.text(pos.node) {
            Some(text) => {
                let (a, b) = edit::word_range(text, edit::floor_boundary(text, pos.offset));
                (Pos::new(pos.node, a), Pos::new(pos.node, b))
            }
            None => (pos, pos),
        }
    }

    /// The range of the block around a boundary point.
    fn block_at(&mut self, map: &Map, pos: Pos) -> (Pos, Pos) {
        let mut cur = editing::element_of(&self.dom, pos.node);
        while let Some(e) = cur {
            if editing::is_block(&self.dom, e) {
                let host = self.c.hosts.text.get_mut().as_mut();
                return (map.edge(&self.dom, host, e, false), map.edge(&self.dom, host, e, true));
            }
            cur = self.dom.flat_parent_element(e);
        }
        (pos, pos)
    }

    /// The range that a press at a boundary point selects: the point, its word, or its block. An element with
    /// `user-select: all` is one piece.
    fn unit_at(&mut self, map: &Map, pos: Pos, count: u32) -> (Pos, Pos) {
        if let Some(all) = editing::user_select_root(&self.dom, pos.node, UserSelect::All) {
            if let (Some(a), Some(b)) = (editing::before(&self.dom, all), editing::after(&self.dom, all)) {
                return (a, b);
            }
        }
        match count {
            1 => (pos, pos),
            2 => self.word_at(pos),
            _ => self.block_at(map, pos),
        }
    }

    /// The default action of a press of the primary button in the document, outside of a text control: the
    /// selection starts at the point. `count` is the number of presses at this place.
    pub(crate) fn document_pointer_down(&mut self, x: f32, y: f32, count: u32, to: Option<NodeId>) {
        self.input.doc_drag = None;
        let Some(to) = to else { return };
        // A press on a control does not change the selection of the document.
        let mut cur = Some(to);
        while let Some(e) = cur {
            if ["button", "select", "input", "option", "label", "summary"].iter().any(|name| self.dom.is_html(e, name)) {
                return;
            }
            cur = self.dom.flat_parent_element(e);
        }
        if editing::user_select(&self.dom, to) == UserSelect::None {
            return;
        }
        // The next edit of an editing host is a new entry of its history.
        self.dom.document_data_mut().edits.end_group();
        let shift = self.input.modifiers.shift;
        let found = |page: &mut Page| {
            page.update_layout();
            let map = page.selection_map()?;
            let pos = map.position_at(&page.dom, page.c.hosts.text.get_mut().as_mut(), x, y, Some(to), false)?;
            Some((map, pos))
        };
        let Some((_, pos)) = found(self) else {
            self.set_user_selection(None);
            return;
        };
        let old = self.dom.doc_selection();
        let extend = shift && old.is_some() && count == 1;
        if !extend {
            // A listener can cancel the start of a selection. It can change the document too: the place comes
            // from the new layout.
            let target = pos.node;
            if !self.dispatch_event(target, DomEvent::new("selectstart", true, true)) {
                return;
            }
        }
        let Some((map, pos)) = found(self) else { return };
        if editing::user_select(&self.dom, pos.node) == UserSelect::None {
            return;
        }
        let root = editing::user_select_root(&self.dom, pos.node, UserSelect::Contain);
        if let (true, Some((anchor, _))) = (extend, old) {
            self.set_user_selection(Some((anchor, pos)));
            self.input.doc_drag = Some(DocDrag { base: (anchor, anchor), count: 1, root });
            return;
        }
        let base = self.unit_at(&map, pos, count);
        self.set_user_selection(Some(base));
        self.input.column = None;
        self.input.doc_drag = Some(DocDrag { base, count, root });
    }

    /// Moves the focus of the selection to the pointer while the primary button is down.
    pub(crate) fn document_drag(&mut self, x: f32, y: f32) {
        let Some((base, count, root)) = self.input.doc_drag.as_ref().map(|d| (d.base, d.count, d.root)) else { return };
        self.update_layout();
        let Some(map) = self.selection_map() else { return };
        // An editing host keeps the selection. A selection that starts outside of the editing hosts can go
        // over one.
        let Some(pos) = map.position_at(&self.dom, self.c.hosts.text.get_mut().as_mut(), x, y, root, root.is_some()) else { return };
        if [base.0, base.1].iter().any(|p| !self.dom.is_connected(p.node)) {
            self.input.doc_drag = None;
            return;
        }
        let unit = self.unit_at(&map, pos, count);
        let to = if editing::compare(&self.dom, unit.0, base.0) == Ordering::Less {
            (base.1, unit.0)
        } else if editing::compare(&self.dom, unit.1, base.1) == Ordering::Greater {
            (base.0, unit.1)
        } else {
            base
        };
        self.set_user_selection(Some(to));
    }

    /// The editing host that the user edits now: the selection is in it, and it has the focus. `None` while a
    /// text control has the focus.
    pub(crate) fn editing_focus(&self) -> Option<NodeId> {
        let (_, at) = self.dom.doc_selection()?;
        let host = editing::editing_host(&self.dom, at.node)?;
        let focus = self.dom.document_data().focus;
        let has_focus = match focus {
            Some(f) => f == host || self.dom.composed_contains(host, f) && text_control_kind(&self.dom, f).is_none(),
            // In design mode the document has no element with the focus.
            None => self.dom.document_data().design_mode,
        };
        has_focus.then_some(host)
    }

    /// The default action of a key for the selection of the document: the arrow keys, Home, and End move the
    /// focus of the selection. Without the Shift key they move the caret of an editing host. Returns true if
    /// the page used the key.
    pub(crate) fn selection_key(&mut self, key: &Key, m: Modifiers) -> bool {
        if !matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End) {
            return false;
        }
        let host = self.editing_focus();
        let Some((anchor, focus)) = self.dom.doc_selection() else { return false };
        if host.is_none() && !m.shift {
            return false;
        }
        let Some(root) = host.or_else(|| self.selection_root()) else { return false };
        self.update_layout();
        let Some(map) = self.selection_map() else { return false };
        let dom = &self.dom;
        let text = self.c.hosts.text.get_mut().as_mut();
        let word = m.ctrl || m.alt;
        let rtl = editing::element_of(dom, focus.node).and_then(|e| dom.style(e)).is_some_and(|s| s.direction == Direction::Rtl);
        let place = map.place(dom, text, focus);
        let mut column = None;
        // In a vertical line, the keys of the vertical axis move along the line, and the keys of the horizontal
        // axis move to the next line of the block and to the line before it.
        let key = &match (place.map_or(Mode::Htb, |p| p.mode), key) {
            (Mode::Htb, key) => key.clone(),
            (Mode::Slr, Key::ArrowUp) | (Mode::Vrl | Mode::Vlr, Key::ArrowDown) => Key::ArrowRight,
            (Mode::Slr, Key::ArrowDown) | (Mode::Vrl | Mode::Vlr, Key::ArrowUp) => Key::ArrowLeft,
            (Mode::Vrl, Key::ArrowLeft) | (Mode::Vlr | Mode::Slr, Key::ArrowRight) => Key::ArrowDown,
            (Mode::Vrl, Key::ArrowRight) | (Mode::Vlr | Mode::Slr, Key::ArrowLeft) => Key::ArrowUp,
            (_, key) => key.clone(),
        };
        let to = match key {
            Key::ArrowLeft | Key::ArrowRight => {
                let forward = (*key == Key::ArrowRight) != rtl;
                if !m.shift && anchor != focus && !word && !m.meta {
                    // The caret goes to the end of the selection on the side of the key.
                    let first = if editing::compare(dom, anchor, focus) == Ordering::Less { anchor } else { focus };
                    Some(if forward == (first == anchor) { focus } else { anchor })
                } else if m.meta {
                    map.line_edge(dom, text, focus, forward, root)
                } else if word {
                    map.word(dom, text, focus, forward, root)
                } else {
                    // One place on the screen: the key says the side, also in text of the other direction.
                    map.visual_step(dom, text, focus, *key == Key::ArrowRight, root)
                }
            }
            Key::ArrowUp | Key::ArrowDown => {
                let down = *key == Key::ArrowDown;
                let x = self.input.column.or(place.map(|p| p.along())).unwrap_or(0.0);
                column = Some(x);
                // Above the first line the caret goes to the start, and below the last line to the end.
                Some(map.vertical(dom, text, focus, down, x, root).unwrap_or_else(|| map.edge(dom, text, root, down)))
            }
            Key::Home | Key::End => {
                let end = *key == Key::End;
                if m.ctrl || m.meta {
                    Some(map.edge(dom, text, root, end))
                } else {
                    map.line_edge(dom, text, focus, end, root)
                }
            }
            _ => None,
        };
        let to = to.unwrap_or(focus);
        let rect = map.place(dom, text, to).map(|p| p.rect);
        self.dom.document_data_mut().edits.end_group();
        self.set_user_selection(Some(if m.shift { (anchor, to) } else { (to, to) }));
        self.input.column = column;
        self.input.blink_start = self.c.hosts.clock.now();
        self.c.paint_dirty = true;
        if let Some(rect) = rect {
            self.show_caret(rect);
        }
        true
    }

    /// Selects all of the document, or all of the editing host with the focus.
    pub(crate) fn select_all_document(&mut self) -> bool {
        let Some(root) = self.editing_focus().or_else(|| self.selection_root()) else { return false };
        let target = self.dom.document_data().focus.unwrap_or(root);
        if !self.dispatch_event(target, DomEvent::new("selectstart", true, true)) || !self.dom.is_connected(root) {
            return false;
        }
        self.update_layout();
        let Some(map) = self.selection_map() else { return false };
        let text = self.c.hosts.text.get_mut().as_mut();
        let range = (map.edge(&self.dom, text, root, false), map.edge(&self.dom, text, root, true));
        self.set_user_selection(Some(range));
        true
    }

    /// The text of the selection of this document, as the user sees it. A text control with the focus gives
    /// the selected part of its value; a password field gives nothing.
    pub(crate) fn selected_text_local(&self) -> String {
        if let Some(n) = self.dom.document_data().focus.filter(|n| text_control_kind(&self.dom, *n).is_some()) {
            if text_control_kind(&self.dom, n) == Some(TextInputKind::Password) {
                return String::new();
            }
            let value = self.dom.control_value(n);
            let (a, b) = self.dom.selection(n);
            let (a, b) = (edit::floor_boundary(&value, a.min(b)), edit::floor_boundary(&value, a.max(b)));
            return value[a..b].to_string();
        }
        match editing::range(&self.dom) {
            Some((start, end, _)) => editing::shown_text(&self.dom, start, end).0,
            None => String::new(),
        }
    }

    /// The HTML of the selection of this document. A text control gives none.
    pub(crate) fn selected_html_local(&self) -> String {
        if self.dom.document_data().focus.is_some_and(|n| text_control_kind(&self.dom, n).is_some()) {
            return String::new();
        }
        match editing::range(&self.dom) {
            Some((start, end, _)) => editing::html_of(&self.dom, start, end),
            None => String::new(),
        }
    }

    /// The work of `pump` for the selection: the `selectionchange` event at the document, and a new paint.
    pub(crate) fn selection_before_update(&mut self) {
        if self.dom.document_data().selection_watch {
            // A script has the Range object of the selection and can change it without a call of `Selection`.
            self.task(|vm| crate::js::hook(vm, "syncSelection", &[]));
        }
        let epoch = self.dom.document_data().selection_epoch;
        if epoch == self.input.selection_seen {
            return;
        }
        self.input.selection_seen = epoch;
        self.c.paint_dirty = true;
        let document = self.dom.document();
        self.dispatch_event(document, DomEvent::new("selectionchange", false, false));
    }

    /// The work of `pump` for the highlights of `CSS.highlights`: the bindings give the list after a change, and a change
    /// of a range asks for a new paint.
    pub(crate) fn highlights_before_update(&mut self) {
        if self.dom.document_data().highlights.changed {
            self.task(|vm| crate::js::hook(vm, "syncHighlights", &[]));
        }
        if !self.dom.document_data().highlights.list.is_empty() {
            let edits = crate::dom::state(&self.dom).range_edits;
            if std::mem::replace(&mut self.c.highlight_edits, edits) != edits {
                self.c.highlights_changed(true);
            }
        }
    }

    /// The colors of the selected text of an element: the color behind the text, and the color of the text if
    /// `::selection` gives one.
    fn selection_colors(&self, element: NodeId, active: bool) -> (Color, Option<Color>) {
        let default = if active { super::text::SELECTION } else { super::text::SELECTION_INACTIVE };
        let mut cur = Some(element);
        while let Some(e) = cur {
            if let Some(s) = self.dom.pseudo_style(e, Pseudo::Selection) {
                let background = Some(s.background_color.resolve(s.color)).filter(|c| !c.is_transparent()).unwrap_or(default);
                let own = self.dom.style(element).map(|own| own.color);
                return (background, Some(s.color).filter(|c| Some(*c) != own));
            }
            cur = self.dom.flat_parent_element(e);
        }
        (default, None)
    }

    /// What the display list shows of the selection: the selected parts of the text fragments, the selected
    /// images, and the caret of an editing host. `update` calls this before it builds the display list.
    pub(crate) fn paint_selection(&mut self) -> SelectionPaint {
        let mut out = SelectionPaint::default();
        // The text of a composition in an editing host has a line under it.
        if let Some((from, to)) = self.rich_composition_range() {
            if let Some(map) = self.selection_map() {
                for part in map.range_parts(&self.dom, self.c.hosts.text.get_mut().as_mut(), from, to) {
                    let color = editing::element_of(&self.dom, part.node).and_then(|e| self.dom.style(e)).map_or(Color::BLACK, |s| s.color);
                    if part.text.is_some() {
                        let key = (part.node, part.src.0 as u32, part.src.1 as u32);
                        out.text.entry(key).or_insert_with(TextMark::default).underline = Some((part.x.0, part.x.1, color));
                    }
                }
            }
        }
        let Some((start, end, _)) = editing::range(&self.dom) else { return out };
        let Some((_, focus)) = self.dom.doc_selection() else { return out };
        let host = self.editing_focus();
        if start == end && (host.is_none() || !self.input.caret_on) {
            return out;
        }
        let Some(map) = self.selection_map() else { return out };
        let active = self.c.has_focus;
        if start != end {
            let parts = map.range_parts(&self.dom, self.c.hosts.text.get_mut().as_mut(), start, end);
            for part in parts {
                let Some(element) = editing::element_of(&self.dom, part.node) else { continue };
                if editing::user_select(&self.dom, element) == UserSelect::None {
                    continue;
                }
                let (background, color) = self.selection_colors(element, active);
                match part.text {
                    Some(_) => {
                        let key = (part.node, part.src.0 as u32, part.src.1 as u32);
                        out.text.entry(key).or_insert_with(TextMark::default).range = Some((part.x.0, part.x.1, background, color));
                    }
                    None => {
                        out.pieces.insert(part.node, Color { a: PIECE.a, ..background });
                    }
                }
            }
            return out;
        }
        // The caret of the editing host.
        let Some(place) = map.place(&self.dom, self.c.hosts.text.get_mut().as_mut(), focus) else { return out };
        let style = editing::element_of(&self.dom, focus.node).and_then(|e| self.dom.style(e));
        let (color, shape) = style.map_or((Color::BLACK, CaretShape::Auto), |s| (s.caret_color(), s.inherited.text.caret_shape));
        let advance = match shape {
            CaretShape::Auto | CaretShape::Bar => 0.0,
            _ => map.caret_advance(&self.dom, self.c.hosts.text.get_mut().as_mut(), focus, &place),
        };
        match (place.leaf.and_then(|at| map.leaf_key(at)), place.boxed) {
            (Some((key, rect)), _) => {
                out.text.entry(key).or_insert_with(TextMark::default).caret = Some((place.along_in(rect), advance, color, shape));
            }
            (None, Some(n)) => {
                if let Some(rect) = map.box_rect(n) {
                    let mut caret = Rect::new(place.rect.x - rect.x, place.rect.y - rect.y, place.rect.width, place.rect.height);
                    if advance > 0.0 && !place.mode.is_vertical() {
                        caret.width = advance;
                    }
                    out.caret = Some((n, caret, color, shape));
                }
            }
            _ => {}
        }
        out
    }

    /// The rectangle of the caret of the editing host in the viewport.
    pub(crate) fn document_caret_rect(&mut self) -> Option<Rect> {
        let (_, focus) = self.dom.doc_selection()?;
        let map = self.selection_map()?;
        map.place(&self.dom, self.c.hosts.text.get_mut().as_mut(), focus).map(|p| p.rect)
    }

    /// The default action of a key in the document, outside of a text control: the shortcuts of the clipboard
    /// and of the selection, and the keys that move the focus of the selection.
    pub(crate) fn document_key(&mut self, key: &Key, m: Modifiers) -> bool {
        if let (true, Key::Character(c)) = (m.ctrl || m.meta, key) {
            match c.to_ascii_lowercase() {
                'a' => return self.select_all(),
                'c' => return self.copy(),
                'x' => return self.cut(),
                'v' => return self.paste(),
                _ => {}
            }
        }
        self.rich_key(key, m) || self.selection_key(key, m)
    }

    /// Dispatches a clipboard event at the element with the focus, or at the body.
    fn clipboard_event(&mut self, kind: &'static str, text: String, html: String) -> crate::js::editing::ClipboardResult {
        let dom = &self.dom;
        let target = dom.document_data().focus.or_else(|| {
            let root = dom.root_element()?;
            dom.children(root).find(|c| dom.is_html(*c, "body")).or(Some(root))
        });
        let none = crate::js::editing::ClipboardResult { go: true, text: String::new(), html: String::new() };
        let Some(target) = target else { return none };
        self.dom.document_data_mut().pinned.push(target);
        self.task(move |vm| crate::js::editing::fire_clipboard(vm, target, kind, &text, &html)).unwrap_or(none)
    }

    /// A copy or a cut of the user in this document: the `copy` or `cut` event, then the default action. A
    /// listener that cancels the event gives its own data to the clipboard.
    fn copy_local(&mut self, cut: bool) -> bool {
        let result = self.clipboard_event(if cut { "cut" } else { "copy" }, String::new(), String::new());
        if !result.go {
            if result.text.is_empty() && result.html.is_empty() {
                return false;
            }
            self.write_clipboard(&result.text);
            if !result.html.is_empty() {
                self.write_clipboard_html(&result.html);
            }
            return true;
        }
        if self.dom.document_data().focus.is_some_and(|n| text_control_kind(&self.dom, n).is_some()) {
            return if cut { self.cut_control() } else { self.copy_control() };
        }
        let (text, html) = (self.selected_text_local(), self.selected_html_local());
        if text.is_empty() && html.is_empty() {
            return false;
        }
        if cut && !self.can_edit_selection() {
            return false;
        }
        self.write_clipboard(&text);
        self.write_clipboard_html(&html);
        if cut {
            self.delete_selection_by("deleteByCut");
        }
        true
    }

    /// A paste of the user in this document: the `paste` event with the data of the clipboard, then the default
    /// action. Only a text control and an editing host take the data.
    fn paste_local(&mut self) -> bool {
        let text = self.read_clipboard();
        let html = self.read_clipboard_html();
        let result = self.clipboard_event("paste", text.clone().unwrap_or_default(), html.clone().unwrap_or_default());
        if !result.go {
            return false;
        }
        if self.dom.document_data().focus.is_some_and(|n| text_control_kind(&self.dom, n).is_some()) {
            return self.paste_control(text);
        }
        self.paste_into_host(text, html)
    }

    /// Copies the selection to the clipboard: the selection of the text control with the focus, or the selection
    /// of the document. The document that gets the keys gets a `copy` event first. Returns false if nothing
    /// went to the clipboard.
    pub fn copy(&mut self) -> bool {
        self.in_key_frame(|page| page.copy_local(false))
    }

    /// Copies the selection, then removes it. Only a text control and an editing host lose the selected content.
    /// The document gets a `cut` event first.
    pub fn cut(&mut self) -> bool {
        self.in_key_frame(|page| page.copy_local(true))
    }

    /// Replaces the selection of the text control or of the editing host with the focus with the data of the
    /// clipboard. The document gets a `paste` event first.
    pub fn paste(&mut self) -> bool {
        self.in_key_frame(|page| page.paste_local())
    }

    /// Selects all: the text of the text control with the focus, the content of the editing host with the
    /// focus, or the document.
    pub fn select_all(&mut self) -> bool {
        self.in_key_frame(|page| page.select_all_control() || page.select_all_document())
    }

    /// Runs a function in the frame that gets the keys: the frame whose `iframe` element has the focus in each
    /// document from the page down.
    pub(crate) fn in_key_frame<T>(&mut self, f: impl FnOnce(&mut Page) -> T) -> T {
        match self.focused_frame() {
            Some((id, _)) if self.enter_frame(id) => {
                let out = self.in_key_frame(f);
                self.leave_frame();
                out
            }
            _ => f(self),
        }
    }

    /// The text that the user selected, for the clipboard of the host. The selection is the selection of the
    /// document that gets the keys: the document of the page, or the document of the frame with the focus.
    /// White space collapses as on the screen, and a block starts a new line.
    pub fn selected_text(&mut self) -> String {
        self.in_key_frame(|page| page.selected_text_local())
    }

    /// The HTML of the selection, for the clipboard of the host. It has no `script` element.
    pub fn selected_html(&mut self) -> String {
        self.in_key_frame(|page| page.selected_html_local())
    }

    /// Removes the selection of the document that gets the keys.
    pub fn clear_selection(&mut self) {
        self.in_key_frame(|page| {
            page.input.doc_drag = None;
            page.set_user_selection(None);
        });
    }

    /// States the modifier keys that are down, for the pointer events that come next: a press with the Shift
    /// key moves the focus of the selection. The state stays until the next call.
    pub fn set_modifiers(&mut self, modifiers: Modifiers) {
        self.input.modifiers = modifiers;
        let children: Vec<u32> = self.c.frames.iter().filter(|f| f.realm.is_some()).map(|f| f.id).collect();
        for id in children {
            self.in_frame(id, |page| page.input.modifiers = modifiers);
        }
    }

    /// A point of the viewport as a place in the selection (for tests and tools): the node and the offset.
    #[doc(hidden)]
    pub fn position_at(&mut self, x: f32, y: f32) -> Option<Pos> {
        self.update_layout();
        let Point { x, y } = self.c.view().point_in_page(Point::new(x, y));
        let within = self.element_at(x, y);
        let map = self.selection_map()?;
        map.position_at(&self.dom, self.c.hosts.text.get_mut().as_mut(), x, y, within, false)
    }

    /// The selection of the document of the page: the anchor and the focus.
    pub fn document_selection(&self) -> Option<(Pos, Pos)> {
        self.dom.doc_selection()
    }

    /// Sets the selection of the document of the page, or removes it. An input method of the host and a tool
    /// use this function.
    pub fn set_document_selection(&mut self, to: Option<(Pos, Pos)>) {
        self.set_user_selection(to);
    }
}
