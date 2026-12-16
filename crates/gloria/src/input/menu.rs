//! The context menu (docs/browser-design.md, section 7, "The context menu"): a long press of a finger, a press of the
//! secondary button, and the context-menu key dispatch `contextmenu`. If no listener cancels it, the host gets the
//! facts for a menu (`PageEvent::ContextMenu`). The page has no menu of its own.

use super::pointer::{Pointer, MOUSE};
use super::{drag::Press, text_control_kind, TextInputKind};
use crate::dom::{DomTree, NodeId, Pos};
use crate::editing as doc;
use crate::forms;
use crate::geom::{Point, Rect};
use crate::navigate::PageEvent;
use crate::page::{EventField, Key, Modifiers, Page, PointerButton};
use crate::style::{TouchCallout, UserSelect};

/// The action of the user that asked for a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuSource {
    /// A long press of a finger.
    Touch,
    /// A press of the secondary button.
    Mouse,
    /// The context-menu key, or Shift+F10.
    Keyboard,
}

/// The facts for a context menu of the host (`PageEvent::ContextMenu`). The place can be in a frame of any origin: the
/// facts are for the user, and the document around the frame does not get them.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextMenu {
    pub source: MenuSource,
    /// The place in the viewport of the host (`Page::set_viewport`).
    pub x: f32,
    pub y: f32,
    /// The absolute URL of the link at the place. Its scheme can be each one, also `javascript:`.
    pub link_url: Option<String>,
    pub link_text: String,
    /// The absolute URL of the image at the place. It can be a `data:` URL or a `blob:` URL.
    pub image_url: Option<String>,
    /// The text that the user selected. `Page::copy` copies it. It is empty for a password.
    pub selected_text: String,
    /// The place is in a text control or in an editing host that the user can change: `Page::paste` and `Page::cut` work.
    pub editable: bool,
    /// The place is in a password field.
    pub password: bool,
}

/// What a long press does after its event.
pub(super) enum AfterPress {
    Done,
    /// The page selects the word at the point.
    Select(NodeId),
}

impl Page {
    /// Dispatches `contextmenu`. Returns true if no listener canceled it and if the element is still at the point.
    fn fire_context_menu(&mut self, target: NodeId, at: Point, pointer: Pointer, button: i32) -> bool {
        self.hold(&[target]);
        let event = pointer.event("contextmenu", at, PointerButton::Secondary, button == 2).set("button", EventField::Number(button as f64));
        if !self.tell(target, event) || !self.dom.is_connected(target) {
            return false;
        }
        self.update_layout();
        true
    }

    /// The element at the point is the element that got the event. A listener can put another one there: the user did
    /// not select that one.
    fn still_at(&self, target: NodeId, at: Point) -> bool {
        self.element_at(at.x, at.y) == Some(target)
    }

    /// The link and the image at an element.
    fn menu_facts(&self, target: NodeId, at: Point) -> (Option<NodeId>, Option<String>) {
        let dom = &self.dom;
        let chain = std::iter::successors(Some(target), |n| dom.flat_parent_element(*n));
        let link = self.link_in_copy(target, at.x, at.y).or_else(|| chain.into_iter().find(|n| crate::navigate::link_href(dom, *n).is_some()));
        let is_image = dom.is_html(target, "img") || (dom.is_html(target, "input") && forms::input_type(dom, target) == "image") || crate::svg::inline::is_svg(dom, target, "image");
        let image = if is_image { self.c.element_source(dom, target).map(|s| s.0) } else { None };
        (link, image)
    }

    /// Gives the host the facts at an element of the current document.
    fn offer_menu(&mut self, target: NodeId, at: Point, source: MenuSource, selected: bool) {
        let (link, image_url) = self.menu_facts(target, at);
        let dom = &self.dom;
        let href = link.and_then(|n| crate::navigate::link_href(dom, n));
        let link_url = href.map(|h| crate::navigate::resolve(&self.c.base_url, crate::ascii::trim_c0_space(h)));
        let link_text = link.map(|n| doc::text_of(dom, Pos::new(n, 0), Pos::new(n, dom.children(n).count()))).unwrap_or_default();
        let kind = text_control_kind(dom, target);
        let editable = match kind {
            Some(_) => forms::is_mutable(dom, target),
            None => doc::editing_host(dom, target).is_some(),
        };
        let selected_text = if selected { self.selected_text_local() } else { String::new() };
        let Some(Rect { x, y, .. }) = self.on_screen(Rect::new(at.x, at.y, 0.0, 0.0)) else { return };
        let menu = ContextMenu { source, x, y, link_url, link_text, image_url, selected_text, editable, password: kind == Some(TextInputKind::Password) };
        self.events.push(PageEvent::ContextMenu(menu));
    }

    // ---- The mouse and the keyboard ----

    /// The default action of a press of the secondary button, before the menu: the focus and the caret go to the point. A
    /// press on the selection keeps it.
    pub(super) fn menu_pointer_down(&mut self, to: Option<NodeId>, x: f32, y: f32) {
        let Some(to) = to else { return };
        if self.selection_hit(to, Point::new(x, y)).is_some() {
            return;
        }
        let control = text_control_kind(&self.dom, to).is_some();
        let focus = self.focus_target(to);
        self.focus_by_press(focus, control);
        if !self.dom.is_connected(to) {
            return;
        }
        if control {
            self.set_user_selection(None);
            self.begin_selection(to, x, y, 1);
        } else {
            self.document_pointer_down(x, y, 1, Some(to));
        }
        (self.input.drag, self.input.doc_drag) = (None, None);
    }

    /// The menu of the secondary button. The pointer is down.
    pub(crate) fn mouse_menu(&mut self, x: f32, y: f32) {
        let at = Point::new(x, y);
        let Some(target) = self.element_at(x, y) else { return };
        if self.fire_context_menu(target, at, MOUSE, 2) && self.still_at(target, at) {
            self.offer_menu(target, at, MenuSource::Mouse, true);
        }
    }

    /// The default action of the context-menu key: the menu is at the caret, at the element with the focus, or at the
    /// start of the selection. Returns true if it is this key.
    pub(crate) fn menu_key(&mut self, key: &Key, m: Modifiers) -> bool {
        let Key::Other(name) = key else { return false };
        if name != "ContextMenu" && !(name == "F10" && m.shift) {
            return false;
        }
        let focus = self.dom.document_data().focus;
        let middle = |r: Rect| Point::new(r.x, r.y + r.height / 2.0);
        let control = focus.filter(|n| text_control_kind(&self.dom, *n).is_some());
        let mut target = focus;
        let at = if let Some(n) = control {
            self.caret_rect(n).map(middle)
        } else if let Some(r) = focus.filter(|_| self.editing_focus().is_none()).and_then(|n| self.box_of(n)).map(|b| b.rect) {
            Some(Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0))
        } else {
            let start = doc::range(&self.dom).map(|r| r.0);
            target = start.and_then(|p| doc::element_of(&self.dom, p.node)).or(focus);
            let map = self.selection_map();
            let text = self.c.hosts.text.get_mut().as_mut();
            start.and_then(|p| map?.place(&self.dom, text, p)).map(|p| middle(p.rect))
        };
        let at = at.unwrap_or(Point::new(1.0, 1.0));
        if let Some(target) = target.or_else(|| self.element_at(at.x, at.y)).or_else(|| self.key_target()) {
            if self.fire_context_menu(target, at, MOUSE, -1) {
                self.offer_menu(target, at, MenuSource::Keyboard, true);
            }
        }
        true
    }

    // ---- The long press ----

    /// The event of a long press in the document of the finger, and the menu of a link or an image. A draggable element
    /// waits for a move of the finger (`Page::start_drag`).
    pub(super) fn long_press_menu(&mut self, target: NodeId, at: Point, pointer: Pointer) -> AfterPress {
        if !self.fire_context_menu(target, at, pointer, -1) || !self.still_at(target, at) {
            return AfterPress::Done;
        }
        self.input.press = self.drag_press(target, at, 2).filter(Press::is_element);
        let (link, image) = self.menu_facts(target, at);
        if link.is_some() || image.is_some() {
            let callout = self.dom.style(target).is_none_or(|s| s.inherited.text.touch_callout != TouchCallout::None);
            if callout {
                self.offer_menu(target, at, MenuSource::Touch, false);
            }
            return AfterPress::Done;
        }
        if self.input.press.is_some() {
            return AfterPress::Done;
        }
        if self.selection_hit(target, at).is_some() {
            self.offer_menu(target, at, MenuSource::Touch, true);
            return AfterPress::Done;
        }
        let dom = &self.dom;
        let selectable = match text_control_kind(dom, target) {
            Some(_) => !forms::is_disabled(dom, target),
            None if doc::user_select(dom, target) == UserSelect::None => false,
            None => doc::editing_host(dom, target).is_some() || self.is_text_at(target, at),
        };
        if selectable { AfterPress::Select(target) } else { AfterPress::Done }
    }

    /// True if a line of text is at the point. The selection alone takes the nearest text, also from far away.
    fn is_text_at(&mut self, target: NodeId, at: Point) -> bool {
        let Some(map) = self.selection_map() else { return false };
        let text = self.c.hosts.text.get_mut().as_mut();
        let Some(pos) = map.position_at(&self.dom, text, at.x, at.y, Some(target), false) else { return false };
        let Some(length) = self.dom.text(pos.node).map(str::len) else { return false };
        map.text_parts(&self.dom, text, pos.node, (0, length)).iter().any(|r| r.contains(at.x, at.y))
    }

    /// Selects the word at the point of a long press, and gives the host the menu. The focus and the selection run
    /// listeners, and each one can change the document.
    pub(super) fn long_press_select(&mut self, target: NodeId, at: Point) {
        if !self.dom.is_connected(target) {
            return;
        }
        self.hold(&[target]);
        let control = text_control_kind(&self.dom, target).is_some();
        let host = doc::editing_host(&self.dom, target).is_some();
        let old = self.dom.document_data().focus.is_some_and(|n| text_control_kind(&self.dom, n).is_some());
        if control || host || old {
            let focus = if control || host { self.focus_target(target) } else { None };
            self.focus_by_press(focus, control);
            self.update_layout();
            if !self.dom.is_connected(target) || !self.still_at(target, at) {
                return;
            }
        }
        if control {
            if self.dom.document_data().focus != Some(target) {
                return;
            }
            self.set_user_selection(None);
            self.begin_selection(target, at.x, at.y, 2);
        } else {
            self.document_pointer_down(at.x, at.y, 2, Some(target));
            if !self.dom.is_connected(target) {
                self.input.doc_drag = None;
                return;
            }
            // The space between two words is no word.
            let blank = self.input.doc_drag.is_none() || self.selected_text_local().trim_ascii().is_empty();
            if blank && !host {
                if self.input.doc_drag.take().is_some() {
                    self.set_user_selection(None);
                }
                return;
            }
        }
        self.offer_menu(target, at, MenuSource::Touch, true);
    }
}
