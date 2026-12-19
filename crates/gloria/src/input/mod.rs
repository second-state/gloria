//! User interaction: the focus, text editing, and the default actions of pointer and key events.
//!
//! The functions with `default` in their name are the default actions. `Page::handle_event` calls them after the
//! DOM events of the input event, and only if no listener cancels the event.
//!
//! - [`edit`]: the boundaries in a text and the edit operations on a value. It has no layout.
//! - [`text`]: the lines, the caret, and the display items of the text of a control.
//! - `focus`: the focusable areas, sequential focus navigation, labels, and the state for the on-screen keyboard.
//! - `editing`: the edit operations of the page on the control that has the focus.
//! - `history`: the history of the edits of a text control, for undo and redo.
//! - `select`: the selection of the document by the user, and its paint.
//! - `picker`: the date fields, and the request for a picker of the host.
//! - `pointer`: the capture of a pointer, and the events of the borders of the elements.
//! - `drag`: drag and drop.
//! - `touch`: the fingers of a touch screen: their events, the tap, and the scroll of a drag.
//! - `slider`: the slider of a range control and the swatch of a color control.
//! - `controls`: the activation of check boxes, buttons, `select`, and `details`, and the overlay of the page.

pub mod edit;
pub mod text;

mod controls;
pub(crate) mod drag;
pub(crate) mod editing;
pub(crate) mod focus;
pub(crate) mod gauge;
mod gesture;
mod handles;
mod history;
pub(crate) mod media;
mod menu;
mod parts;
pub(crate) mod picker;
pub(crate) mod pointer;
mod rich;
pub(crate) mod select;
mod slider;
pub(crate) mod touch;

pub use drag::{DragContent, DropEffect};
pub use focus::{is_focusable, labeled_control, sequential_focus_order};
pub(crate) use picker::host_files;
pub use handles::{SelectionEnd, SelectionEnds};
pub use menu::{ContextMenu, MenuSource};
pub use picker::{PickedFile, PickerKind};

use crate::dom::{DomTree, Dom, NodeId};
use crate::geom::{Edges, Point, Rect};
use crate::host::Clipboard;
use crate::layout::fragment::Fragment;
use crate::page::{Key, Modifiers, Page, PointerButton};
use crate::paint::{build, DisplayItem};
use crate::scroll::{Around, Behavior, Intent};
use crate::style::{ComputedStyle, Position};
use std::collections::HashMap;
use std::rc::Rc;

/// The kind of a text control. The host selects the layout of its on-screen keyboard from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextInputKind {
    Text,
    Password,
    Email,
    Number,
    Tel,
    Url,
    Search,
    /// A `textarea`: the Enter key makes a new line.
    Multiline,
}

/// What the Enter key of the on-screen keyboard shows (the `enterkeyhint` attribute, or a default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnterKeyHint {
    Enter,
    Done,
    Go,
    Next,
    Previous,
    Search,
    Send,
}

/// The text control that has the focus and that the user can edit. The host shows its on-screen keyboard for it.
#[derive(Clone, Debug, PartialEq)]
pub struct TextInputState {
    pub node: NodeId,
    /// The border box of the control in the viewport.
    pub rect: Rect,
    /// The caret in the viewport. An input method puts its candidate window near it.
    pub caret: Rect,
    pub kind: TextInputKind,
    pub enter_key_hint: EnterKeyHint,
    pub value: String,
    /// The start and the end of the selection, as byte offsets in `value`.
    pub selection: (usize, usize),
}

/// A composition of the input method: text that shows in the control and that is not in the value.
pub(crate) struct Composition {
    pub node: NodeId,
    pub text: String,
    /// The byte offset of the caret in `text`.
    pub cursor: usize,
}

/// A composition session of the input method: from the `compositionstart` event to the `compositionend` event.
pub(crate) struct Ime {
    /// The text control or the editing host that gets the events.
    pub target: NodeId,
    /// The text of the last `compositionupdate` event.
    pub data: String,
}

/// A selection that the pointer makes while the primary button is down.
pub(crate) struct Drag {
    pub node: NodeId,
    /// The range that the selection always has: one place, or the word of a double click.
    pub start: usize,
    pub end: usize,
}

/// The open list of a drop-down `select`.
pub(crate) struct Popup {
    pub select: NodeId,
    /// The index of the option that shows as selected in the list.
    pub highlighted: Option<usize>,
    pub scroll: f32,
    /// True while the primary button is down in the list.
    pub pressed: bool,
}

/// The state of the page for user interaction.
pub(crate) struct InputState {
    /// The `inputType` of the next `input` event, if it is not `insertText`.
    pub input_type: Option<&'static str>,
    pub composition: Option<Composition>,
    /// The composition of the input method in an editing host.
    pub rich_composition: Option<rich::RichComposition>,
    /// The composition session, for the composition events.
    pub ime: Option<Ime>,
    /// The host sent `KeyDown` and did not send `KeyUp` yet: text that comes now has the events of its key.
    pub key_down: bool,
    /// The time at which the caret started a period in which it shows.
    pub blink_start: f64,
    pub caret_on: bool,
    /// The next paint scrolls the text of the control with the focus so that the caret shows.
    pub reveal_caret: bool,
    /// The next layout scrolls the page so that the element with the focus shows.
    pub reveal_focus: bool,
    pub drag: Option<Drag>,
    /// The press that can start a drag and drop operation.
    pub press: Option<drag::Press>,
    /// The selection that the pointer drags in the document.
    pub doc_drag: Option<select::DocDrag>,
    /// The modifier keys that are down for the pointer events (`Page::set_modifiers`).
    pub modifiers: Modifiers,
    /// The epoch of the selection of the document for which the page dispatched `selectionchange`.
    pub selection_seen: u64,
    /// The histories of the edits of the text controls, for undo and redo.
    pub histories: HashMap<NodeId, history::History>,
    /// The slider that the pointer drags.
    pub slider: Option<slider::SliderDrag>,
    /// The part of the control bar of a media element that the pointer pressed.
    pub media: Option<media::Press>,
    /// The thumb of a scroll bar or the resize handle that the pointer drags.
    pub part: Option<parts::PartDrag>,
    /// The time, the place, and the count of the last press of the primary button.
    pub last_down: Option<(f64, Point, u32)>,
    /// The horizontal place that the caret keeps while it moves up and down.
    pub column: Option<f32>,
    pub popup: Option<Popup>,
    /// The control that failed the validation of a form submission, and the message for the user.
    pub validation: Option<(NodeId, String)>,
    /// The state that the host saw last.
    pub text_input: Option<TextInputState>,
    /// The document asks for the focus of its first `autofocus` element after the first layout.
    pub autofocus: bool,
    /// The element with the focus for which the page did its work (see `Page::sync_focus`).
    pub focus_seen: Option<NodeId>,
    /// The value of the text control with the focus when it got the focus, or at its last `change` event.
    pub focus_value: Option<String>,
}

impl InputState {
    pub fn new() -> InputState {
        InputState {
            composition: None,
            rich_composition: None,
            ime: None,
            key_down: false,
            blink_start: 0.0,
            caret_on: false,
            reveal_caret: false,
            reveal_focus: false,
            drag: None,
            press: None,
            doc_drag: None,
            modifiers: Modifiers::default(),
            selection_seen: 0,
            slider: None,
            media: None,
            part: None,
            histories: HashMap::new(),
            last_down: None,
            input_type: None,
            column: None,
            popup: None,
            validation: None,
            text_input: None,
            autofocus: false,
            focus_seen: None,
            focus_value: None,
        }
    }

    /// The nodes that the state holds. The GC keeps them while a script runs.
    pub fn nodes(&self) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = self.composition.iter().map(|c| c.node).collect();
        out.extend(self.rich_composition.as_ref().map(|c| c.start.node));
        out.extend(self.ime.as_ref().map(|c| c.target));
        out.extend(self.drag.as_ref().map(|d| d.node));
        out.extend(self.press.as_ref().map(|p| p.node));
        if let Some(d) = &self.doc_drag {
            out.extend([d.base.0.node, d.base.1.node]);
            out.extend(d.root);
        }
        out.extend(self.slider.as_ref().map(|d| d.node));
        out.extend(self.media.as_ref().map(|p| p.node));
        out.extend(self.part.as_ref().and_then(|d| d.node()));
        out.extend(self.histories.keys().copied());
        out.extend(self.popup.as_ref().map(|p| p.select));
        out.extend(self.validation.as_ref().map(|v| v.0));
        out.extend(self.focus_seen);
        out
    }

    /// Forgets the nodes that a script removed from the document.
    pub fn forget(&mut self, gone: &dyn Fn(&NodeId) -> bool) {
        self.histories.retain(|n, _| !gone(n));
        if self.composition.as_ref().is_some_and(|c| gone(&c.node)) {
            self.composition = None;
        }
        if self.rich_composition.as_ref().is_some_and(|c| gone(&c.start.node)) {
            self.rich_composition = None;
        }
        if self.ime.as_ref().is_some_and(|c| gone(&c.target)) {
            self.ime = None;
        }
        if self.drag.as_ref().is_some_and(|d| gone(&d.node)) {
            self.drag = None;
        }
        if self.press.as_ref().is_some_and(|p| gone(&p.node)) {
            self.press = None;
        }
        if self.doc_drag.as_ref().is_some_and(|d| gone(&d.base.0.node) || gone(&d.base.1.node) || d.root.as_ref().is_some_and(gone)) {
            self.doc_drag = None;
        }
        if self.slider.as_ref().is_some_and(|d| gone(&d.node)) {
            self.slider = None;
        }
        if self.media.as_ref().is_some_and(|p| gone(&p.node)) {
            self.media = None;
        }
        if self.part.as_ref().and_then(|d| d.node()).is_some_and(|n| gone(&n)) {
            self.part = None;
        }
        if self.popup.as_ref().is_some_and(|p| gone(&p.select)) {
            self.popup = None;
        }
        if self.validation.as_ref().is_some_and(|v| gone(&v.0)) {
            self.validation = None;
        }
        if self.focus_seen.as_ref().is_some_and(gone) {
            self.focus_seen = None;
            self.focus_value = None;
        }
    }

    /// Clears the state that belongs to one document.
    pub fn reset(&mut self) {
        let text_input = self.text_input.take();
        let modifiers = self.modifiers;
        *self = InputState::new();
        self.modifiers = modifiers;
        // The host learns that the text control went away from the difference to this state.
        self.text_input = text_input;
    }
}

/// The time in milliseconds for which the caret shows, and for which it does not show.
const BLINK: f64 = 530.0;
/// The largest time in milliseconds and the largest distance in pixels between the two presses of a double click.
const DOUBLE_CLICK_TIME: f64 = 500.0;
const DOUBLE_CLICK_DISTANCE: f32 = 6.0;
/// The same distance for two taps that are no zoom.
const DOUBLE_TAP_DISTANCE: f32 = 20.0;

/// The kind of the text control of an element, or `None` if the element is not a text control.
/// The date and time types are text controls: Gloria has no pickers for them (`picker`).
pub fn text_control_kind(dom: &Dom, n: NodeId) -> Option<TextInputKind> {
    if dom.is_html(n, "textarea") {
        return Some(TextInputKind::Multiline);
    }
    if !dom.is_html(n, "input") {
        return None;
    }
    let ty = dom.attr(n, "type").unwrap_or("text").to_ascii_lowercase();
    Some(match ty.as_str() {
        "checkbox" | "radio" | "submit" | "reset" | "button" | "image" | "file" | "range" | "color" | "hidden" => return None,
        "password" => TextInputKind::Password,
        "email" => TextInputKind::Email,
        "number" => TextInputKind::Number,
        "tel" => TextInputKind::Tel,
        "url" => TextInputKind::Url,
        "search" => TextInputKind::Search,
        _ => TextInputKind::Text,
    })
}

/// Reads the name of a key with its modifiers, for example `Tab`, `Shift+Tab`, `Ctrl+a`, `ArrowLeft`, `Left`.
/// Tests and the command of the reference backend use this function.
pub fn parse_key(text: &str) -> Option<(Key, Modifiers)> {
    let mut modifiers = Modifiers::default();
    let mut parts: Vec<&str> = text.split('+').collect();
    // `Ctrl++` is the plus key with a modifier.
    let name = match parts.pop()? {
        "" if text.ends_with('+') => {
            parts.pop();
            "+"
        }
        name => name,
    };
    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "shift" => modifiers.shift = true,
            "ctrl" | "control" => modifiers.ctrl = true,
            "alt" | "option" => modifiers.alt = true,
            "meta" | "cmd" | "command" => modifiers.meta = true,
            _ => return None,
        }
    }
    let key = match name.to_ascii_lowercase().as_str() {
        "up" | "arrowup" => Key::ArrowUp,
        "down" | "arrowdown" => Key::ArrowDown,
        "left" | "arrowleft" => Key::ArrowLeft,
        "right" | "arrowright" => Key::ArrowRight,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "home" => Key::Home,
        "end" => Key::End,
        "tab" => Key::Tab,
        "enter" | "return" => Key::Enter,
        "escape" | "esc" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "space" => Key::Space,
        _ => {
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Character(c),
                _ => Key::Other(name.to_string()),
            }
        }
    };
    Some((key, modifiers))
}

/// The names of the elements whose display items `Page::paint_controls` makes.
pub(crate) const CONTROL_NAMES: [&str; 6] = ["input", "textarea", "progress", "meter", "video", "audio"];

/// The box of an element on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BoxGeom {
    /// The border box in the viewport, after all scroll offsets. With a transform, the box has the size of the
    /// layout, and its place is the top left corner of its bounds on the screen. Thus the place of a point in a
    /// box that a transform moved is exact, and in a box that a transform scaled or rotated it is not.
    pub rect: Rect,
    pub border: Edges,
    pub padding: Edges,
}

impl BoxGeom {
    pub fn content(&self) -> Rect {
        self.rect.inset(&self.border).inset(&self.padding)
    }
}

impl Page {
    /// The first box of each element, in the coordinates of the viewport. The result stays for the same facts
    /// (`Core::boxes_key`); a new style with a transform forgets it (`Core::patch_styles`).
    pub(crate) fn boxes(&self) -> Rc<HashMap<NodeId, BoxGeom>> {
        let Some(key) = self.c.boxes_key(&self.dom) else { return Rc::new(self.walk_boxes()) };
        if let Some((_, boxes)) = self.c.boxes_memo.borrow().as_ref().filter(|m| m.0 == key) {
            return boxes.clone();
        }
        let boxes = Rc::new(self.walk_boxes());
        *self.c.boxes_memo.borrow_mut() = Some((key, boxes.clone()));
        boxes
    }

    /// `boxes` without the memo: the walk over the fragment tree.
    pub(crate) fn walk_boxes(&self) -> HashMap<NodeId, BoxGeom> {
        use build::Map;
        type Parent<'a> = Option<(&'a ComputedStyle, Rect)>;
        // `map` has the transforms of the boxes around `f`, and `space` is the nearest box that makes a space.
        fn walk<'a>(page: &Page, f: &'a Fragment, off: Point, top: bool, mut map: Map, mut space: Parent<'a>, out: &mut HashMap<NodeId, BoxGeom>) {
            if crate::guard::stack_low() {
                return;
            }
            let o = f.origin();
            let pos = Point::new(off.x + o.x, off.y + o.y);
            let mut scroll = Point::default();
            if let Some(b) = f.as_box() {
                let mut rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
                if !b.inline {
                    map = map.enter(&b.style, &rect, b.around(), space.as_ref().map(|(s, r)| (*s, r)));
                    if b.style.makes_space() {
                        space = Some((&b.style, rect));
                    }
                }
                if !matches!(map, Map::None) {
                    let bounds = map.bounds(rect);
                    (rect.x, rect.y) = (bounds.x, bounds.y);
                }
                if let Some(n) = b.node {
                    out.entry(n).or_insert(BoxGeom { rect, border: b.border, padding: b.padding });
                }
                scroll = if b.role == "viewport" {
                    page.c.scroll
                } else {
                    b.node.map(|n| page.dom.scroll_offset(n)).unwrap_or_default()
                };
            }
            for c in &f.children {
                // A fixed box does not scroll with the viewport.
                let fixed = top && c.as_box().is_some_and(|cb| cb.style.position == Position::Fixed);
                let child_off = if fixed { pos } else { Point::new(pos.x - scroll.x, pos.y - scroll.y) };
                walk(page, c, child_off, false, map.clone(), space, out);
            }
        }
        let mut out = HashMap::new();
        self.c.update_sticky(&self.dom);
        if let Some(f) = self.c.current_fragment(&self.dom) {
            walk(self, f, Point::default(), true, Map::None, None, &mut out);
        }
        out
    }

    /// The box of one element in the viewport.
    pub(crate) fn box_of(&self, node: NodeId) -> Option<BoxGeom> {
        self.boxes().get(&node).copied()
    }

    /// Gives the page a clipboard. Without one, cut, copy, and paste work only inside the page.
    pub fn set_clipboard(&mut self, clipboard: Box<dyn Clipboard>) {
        self.c.clipboard.host = Some(clipboard);
    }

    /// The nearest ancestor of two elements that contains both, or one of them if it contains the other.
    fn common_ancestor(&self, a: NodeId, b: NodeId) -> Option<NodeId> {
        let mut chain = Vec::new();
        let mut cur = Some(a);
        while let Some(n) = cur {
            chain.push(n);
            cur = self.dom.flat_parent_element(n);
        }
        let mut cur = Some(b);
        while let Some(n) = cur {
            if chain.contains(&n) {
                return Some(n);
            }
            cur = self.dom.flat_parent_element(n);
        }
        None
    }

    /// The default action of a pointer move: the hover state, the selection that the pointer drags, and the
    /// highlight in the list of a `select`.
    pub fn pointer_move_default(&mut self, x: f32, y: f32) {
        self.pointer_move_at(x, y, None);
    }

    /// `pointer_move_default` with the element at the point, if the caller knows it (`Some`).
    pub(crate) fn pointer_move_at(&mut self, x: f32, y: f32, known: Option<Option<NodeId>>) {
        if self.popup_pointer_move(x, y) {
            return;
        }
        if self.part_pointer_move(x, y) {
            return;
        }
        let to = known.unwrap_or_else(|| self.element_at(x, y));
        self.set_hover(to);
        self.media_hover(to);
        self.hover_bar(x, y);
        if self.input.drag.is_some() {
            self.drag_selection(x, y);
        }
        if self.input.doc_drag.is_some() {
            self.document_drag(x, y);
        }
        self.slider_pointer_move(x);
    }

    /// Counts a press of the primary button: the fast presses at one place have the numbers 1, 2, 3, and so on.
    pub(crate) fn count_press(&mut self, x: f32, y: f32) {
        let now = self.c.hosts.clock.now();
        let (time, distance) = if self.touch.tap.is_some() { (gesture::DOUBLE_TAP_TIME, DOUBLE_TAP_DISTANCE) } else { (DOUBLE_CLICK_TIME, DOUBLE_CLICK_DISTANCE) };
        let count = match self.input.last_down {
            Some((then, at, count)) if now - then <= time && (at.x - x).abs() <= distance && (at.y - y).abs() <= distance => count.saturating_add(1),
            _ => 1,
        };
        self.input.last_down = Some((now, Point::new(x, y), count));
    }

    /// The number of the last press of the primary button (`UIEvent.detail` of its events).
    pub(crate) fn click_count(&self) -> u32 {
        self.input.last_down.map_or(1, |(_, _, count)| count)
    }

    /// The default action of a pointer press: the active state, the focus, the caret, and the list of a `select`.
    pub fn pointer_down_default(&mut self, x: f32, y: f32, button: PointerButton) {
        if self.popup_pointer_down(x, y) {
            return;
        }
        self.clear_validation();
        self.input.media = None;
        let to = self.element_at(x, y);
        self.set_hover(to);
        if button != PointerButton::Primary {
            if button == PointerButton::Secondary {
                self.menu_pointer_down(to, x, y);
            }
            return;
        }
        // A finger does not hit a thin bar: the tap is for the content.
        if self.touch.tap.is_none() && self.bar_pointer_down(x, y) {
            return;
        }
        self.set_chain(self.dom.document_data().active, crate::dom::ElementState::ACTIVE, false);
        self.set_chain(to, crate::dom::ElementState::ACTIVE, true);
        self.dom.document_data_mut().active = to;
        if self.touch.tap.is_none() && self.handle_pointer_down(x, y) {
            return;
        }

        // 2 presses at one place select a word, and 3 select all. Two fast taps do not select a word.
        let count = if self.touch.tap.is_some() { 1 } else { (self.click_count().max(1) - 1) % 3 + 1 };

        // A press on the selection or on a draggable element does not start a selection: a move can drag it.
        self.input.press = to.and_then(|n| self.drag_press(n, Point::new(x, y), count));
        // A `use` element gets the focus only for the link at the point in its copy.
        let from = to.filter(|n| !crate::svg::inline::is_svg(&self.dom, *n, "use") || self.dom.has_attr(*n, "tabindex") || self.link_in_copy(*n, x, y).is_some());
        let from = from.or_else(|| self.dom.flat_parent_element(to?));
        let target = from.and_then(|n| self.focus_target(n));
        // A press on a label moves the focus when the click activates the label, not before.
        let on_label = target.is_none() && to.is_some_and(|n| self.label_of(n).is_some());
        if !on_label {
            let ring = target.is_some_and(|n| text_control_kind(&self.dom, n).is_some());
            self.focus_by_press(target, ring);
        }
        match target.filter(|n| text_control_kind(&self.dom, *n).is_some()) {
            _ if self.input.press.as_ref().is_some_and(|p| p.keeps_selection()) => {}
            Some(n) => {
                // The selection is in the control now: the document shows none, as in other browsers.
                self.input.doc_drag = None;
                self.set_user_selection(None);
                self.begin_selection(n, x, y, count);
            }
            None => {
                self.document_pointer_down(x, y, count, to);
                if self.input.press.is_some() {
                    self.input.doc_drag = None;
                }
            }
        }
        if let Some(n) = to {
            if !self.slider_pointer_down(n, x) && !self.media_pointer_down(n, x, y) {
                self.control_pointer_down(n);
            }
        }
    }

    /// The default action of a pointer release. The result is the element that the pointer clicked: the page
    /// dispatches the `click` event to it and then calls `activate`.
    pub fn pointer_up_default(&mut self, x: f32, y: f32, button: PointerButton) -> Option<NodeId> {
        if button != PointerButton::Primary {
            return None;
        }
        self.input.drag = None;
        self.input.doc_drag = None;
        self.release_drag_press();
        self.release_part();
        self.slider_release();
        let pressed = self.dom.document_data_mut().active.take();
        self.set_chain(pressed, crate::dom::ElementState::ACTIVE, false);
        if self.popup_pointer_up(x, y) {
            return None;
        }
        let to = self.element_at(x, y);
        self.common_ancestor(pressed?, to?)
    }

    /// The default action of a pointer cancel: the press ends and nothing is clicked.
    pub fn pointer_cancel_default(&mut self) {
        self.input.press = None;
        self.input.drag = None;
        self.input.doc_drag = None;
        self.release_part();
        self.c.set_hot_bar(0, None);
        self.slider_release();
        let pressed = self.dom.document_data_mut().active.take();
        self.set_chain(pressed, crate::dom::ElementState::ACTIVE, false);
        if let Some(popup) = &mut self.input.popup {
            popup.pressed = false;
        }
        self.set_hover(None);
    }

    /// The default action of a key press. Returns true if the page used the key.
    pub fn default_key_action(&mut self, key: &Key, modifiers: Modifiers) -> bool {
        if self.popup_key(key) {
            return true;
        }
        self.clear_validation();
        if *key == Key::Escape && self.close_request() {
            return true;
        }
        if *key == Key::Tab && !modifiers.ctrl && !modifiers.alt && !modifiers.meta {
            return self.focus_next(modifiers.shift);
        }
        // The keys of the selection of the document and of an editing host.
        let in_control = self.dom.document_data().focus.is_some_and(|n| text_control_kind(&self.dom, n).is_some());
        if !in_control && self.document_key(key, modifiers) {
            return true;
        }
        if let Some(n) = self.dom.document_data().focus {
            if !crate::forms::is_disabled(&self.dom, n) {
                let used = if matches!(key, Key::ArrowUp | Key::ArrowDown) && self.date_key(n, *key == Key::ArrowUp) {
                    true
                } else if text_control_kind(&self.dom, n).is_some() {
                    self.text_key(n, key, modifiers)
                } else {
                    self.control_key(n, key, modifiers)
                };
                if used {
                    return true;
                }
            }
        }
        self.scroll_key(key)
    }

    /// The work of `pump` before style and layout: the caret changes between shown and not shown.
    pub(crate) fn input_before_update(&mut self) {
        self.selection_before_update();
        self.highlights_before_update();
        // The caret shows only in the frame that gets the keys.
        let on = match self.editable_focus().or_else(|| self.editing_focus()) {
            Some(n) if self.c.has_focus && self.caret_stays(n) => true,
            Some(_) if self.c.has_focus => (((self.c.hosts.clock.now() - self.input.blink_start) / BLINK).floor() as i64) % 2 == 0,
            _ => false,
        };
        if on != self.input.caret_on {
            self.input.caret_on = on;
            self.c.paint_dirty = true;
        }
    }

    /// The work of `pump` after style and layout: `autofocus`, and the scroll that shows the element with the focus.
    pub(crate) fn input_after_update(&mut self) {
        // The focus fixup (HTML Standard, section 6.6.6): an element that is inert now, or that has no box because an
        // ancestor went away from the page, loses the focus.
        let lost = |n: &NodeId| crate::toplayer::is_inert(&self.dom, *n) || self.dom.style(*n).is_none_or(|s| s.display == crate::style::Display::None);
        if self.c.fragment.is_some() && self.dom.document_data().focus.is_some_and(|n| lost(&n)) {
            self.focus_element(None, false);
        }
        if self.input.autofocus && self.c.fragment.is_some() {
            self.input.autofocus = false;
            let first = self
                .dom
                .flat_descendants(self.dom.document())
                .into_iter()
                .find(|n| self.dom.has_attr(*n, "autofocus") && is_focusable(&self.dom, *n));
            if let Some(n) = first.filter(|_| self.dom.document_data().focus.is_none()) {
                self.focus_element(Some(n), true);
            }
        }
        // The caret of an editing host stays in the viewport after an edit.
        if self.input.reveal_caret && self.c.fragment.is_some() && self.editing_focus().is_some() {
            self.input.reveal_caret = false;
            if let Some(rect) = self.document_caret_rect() {
                self.show_caret(rect);
            }
        }
        if self.input.reveal_focus && self.c.fragment.is_some() {
            self.input.reveal_focus = false;
            if let Some(n) = self.dom.document_data().focus {
                self.c.show_element(&mut self.dom, n, crate::scroll::IF_NEEDED, Behavior::Auto, Intent::End, Around::Focus);
            }
        }
    }

    /// Scrolls so that the caret of the document shows. `rect` is its place in the viewport.
    pub(crate) fn show_caret(&mut self, rect: Rect) {
        let Some((_, at)) = self.dom.doc_selection() else { return };
        let mut rect = rect.translate(self.c.scroll.x, self.c.scroll.y);
        // The offsets of the containers around the text go away from the place.
        let mut n = at.node;
        while let (Some(p), _) = crate::scroll::containing_block(&self.dom, n) {
            let offset = self.dom.scroll_offset(p);
            rect = rect.translate(offset.x, offset.y);
            n = p;
        }
        self.c.show_rect(&mut self.dom, at.node, rect, crate::scroll::NEAREST, Behavior::Instant, Intent::End, Around::Focus);
    }

    /// True if the caret does not blink (`caret-animation: manual`).
    fn caret_stays(&self, n: NodeId) -> bool {
        let at = self.dom.doc_selection().filter(|_| text_control_kind(&self.dom, n).is_none()).and_then(|(_, focus)| crate::editing::element_of(&self.dom, focus.node));
        self.dom.style(at.unwrap_or(n)).is_some_and(|s| s.inherited.text.caret_animation == crate::style::CaretAnimation::Manual)
    }

    /// The time of the next change of the caret, if a caret shows.
    pub(crate) fn input_next_timer(&self) -> Option<f64> {
        self.editable_focus().or_else(|| self.editing_focus()).filter(|n| !self.caret_stays(*n))?;
        let now = self.c.hosts.clock.now();
        let periods = ((now - self.input.blink_start) / BLINK).floor() + 1.0;
        Some(self.input.blink_start + periods * BLINK)
    }

    /// Makes the display items of the text controls. `update` calls this before it builds the display list.
    pub(crate) fn paint_controls(&mut self) -> HashMap<NodeId, Vec<DisplayItem>> {
        // Most documents have no control: the table of the boxes is not necessary then.
        let controls = crate::page::ElementList::get(&self.c.controls, &self.dom, |e| CONTROL_NAMES.iter().any(|n| e.is_html(n)));
        if controls.is_empty() {
            self.input.reveal_caret &= self.editing_focus().is_some();
            self.c.text_ranges.clear();
            return HashMap::new();
        }
        let boxes = self.boxes();
        let mut out = self.paint_text_controls(&controls, &boxes);
        self.paint_other_controls(&controls, &boxes, &mut out);
        out
    }
}
