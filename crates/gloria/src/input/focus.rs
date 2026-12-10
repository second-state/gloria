//! The focus: the focusable areas, sequential focus navigation, labels, and the state for the on-screen keyboard.
//!
//! HTML Standard, section 6.6 "Focus". An element with `contenteditable` is not a focusable area in this round.

use super::{text_control_kind, EnterKeyHint, TextInputKind, TextInputState};
use crate::dom::{Dom, ElementState, NodeId};
use crate::forms;
use crate::geom::Rect;
use crate::navigate::PageEvent;
use crate::page::Page;
use crate::style::Visibility;

/// The value of the `tabindex` attribute, if it is an integer.
fn tab_index(dom: &Dom, n: NodeId) -> Option<i32> {
    dom.attr(n, "tabindex")?.trim().parse().ok()
}

/// True for a `summary` that is the first `summary` child of a `details` element.
pub(crate) fn is_details_summary(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, "summary")
        && dom.parent_element(n).is_some_and(|p| dom.is_html(p, "details") && dom.children(p).find(|c| dom.is_html(*c, "summary")) == Some(n))
}

/// True if the element can get the focus: it has a box, it is not disabled, and it is a link with `href`,
/// a form control, the `summary` of a `details`, or an element with `tabindex`.
pub fn is_focusable(dom: &Dom, n: NodeId) -> bool {
    if !dom.is_element(n) || dom.layout_rect(n).is_none() || forms::is_disabled(dom, n) {
        return false;
    }
    if dom.style(n).is_some_and(|s| s.visibility != Visibility::Visible) {
        return false;
    }
    let native = ((dom.is_html(n, "a") || dom.is_html(n, "area")) && dom.has_attr(n, "href"))
        || dom.is_html(n, "button")
        || dom.is_html(n, "select")
        || dom.is_html(n, "textarea")
        || (dom.is_html(n, "input") && !dom.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("hidden")))
        || is_details_summary(dom, n);
    native || tab_index(dom, n).is_some()
}

/// The elements that the Tab key visits, in order: first the elements with a positive `tabindex` in the order of
/// the numbers, then the other focusable elements in tree order. An element with a negative `tabindex` is not in
/// the list. Of the radio buttons of one group, only the checked one is in the list, or the first one.
pub fn sequential_focus_order(dom: &Dom) -> Vec<NodeId> {
    let mut positive: Vec<(i32, NodeId)> = Vec::new();
    let mut rest = Vec::new();
    for n in dom.descendants(dom.document()) {
        if !is_focusable(dom, n) {
            continue;
        }
        if forms::is_radio(dom, n) && !dom.checked(n) {
            let group = forms::radio_group(dom, n);
            if group.iter().any(|r| dom.checked(*r)) || group.iter().find(|r| is_focusable(dom, **r)) != Some(&n) {
                continue;
            }
        }
        match tab_index(dom, n) {
            Some(i) if i < 0 => {}
            Some(i) if i > 0 => positive.push((i, n)),
            _ => rest.push(n),
        }
    }
    // The sort is stable: elements with the same number stay in tree order.
    positive.sort_by_key(|(i, _)| *i);
    positive.into_iter().map(|(_, n)| n).chain(rest).collect()
}

fn is_labelable(dom: &Dom, n: NodeId) -> bool {
    ["button", "meter", "output", "progress", "select", "textarea"].iter().any(|name| dom.is_html(n, name))
        || (dom.is_html(n, "input") && !dom.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("hidden")))
}

/// The control of a `label`: the element that the `for` attribute names, or the first labelable descendant.
pub fn labeled_control(dom: &Dom, label: NodeId) -> Option<NodeId> {
    match dom.attr(label, "for") {
        Some(id) => dom
            .descendants(dom.document())
            .into_iter()
            .find(|n| dom.element(*n).is_some_and(|e| e.id() == Some(id)))
            .filter(|n| is_labelable(dom, *n)),
        None => dom.descendants(label).into_iter().find(|n| is_labelable(dom, *n)),
    }
}

impl Page {
    /// The element that has the focus.
    pub fn focused(&self) -> Option<NodeId> {
        self.focus
    }

    /// The nearest element that can get the focus: the element or one of its ancestors.
    pub(crate) fn focus_target(&self, from: NodeId) -> Option<NodeId> {
        let mut cur = Some(from);
        while let Some(n) = cur {
            if is_focusable(&self.dom, n) {
                return Some(n);
            }
            cur = self.dom.parent_element(n);
        }
        None
    }

    /// The nearest `label` that is the element or one of its ancestors.
    pub(crate) fn label_of(&self, from: NodeId) -> Option<NodeId> {
        let mut cur = Some(from);
        while let Some(n) = cur {
            if self.dom.is_html(n, "label") {
                return Some(n);
            }
            cur = self.dom.parent_element(n);
        }
        None
    }

    /// Moves the focus to an element, or removes the focus (`None`). `ring` tells whether the element shows a
    /// focus ring (`:focus-visible`): true for the keyboard, and for a text control in each case.
    pub fn focus_element(&mut self, node: Option<NodeId>, ring: bool) {
        if self.focus == node {
            if let Some(n) = node {
                self.dom.set_state(n, ElementState::FOCUS_VISIBLE, ring);
            }
            return;
        }
        // The composition belongs to the old control. Its text is not in the value: it goes away.
        if self.input.composition.take().is_some() {
            self.paint_dirty = true;
        }
        if let Some(old) = self.focus {
            // The `change` event and the `blur` event of the old element fire here.
            self.dom.set_state(old, ElementState::FOCUS, false);
            self.dom.set_state(old, ElementState::FOCUS_VISIBLE, false);
        }
        if self.input.popup.as_ref().is_some_and(|p| Some(p.select) != node) {
            self.input.popup = None;
        }
        self.focus = node;
        self.input.drag = None;
        self.input.column = None;
        if let Some(new) = node {
            // The `focus` event of the new element fires here.
            self.dom.set_state(new, ElementState::FOCUS, true);
            self.dom.set_state(new, ElementState::FOCUS_VISIBLE, ring);
            self.input.reveal_focus = true;
            self.input.reveal_caret = true;
        }
        self.input.blink_start = self.hosts.clock.now();
        self.paint_dirty = true;
    }

    /// Sequential focus navigation: moves the focus to the next element of the order, or to the element before
    /// (`backward`). After the last element comes the first one. Returns false if no element can get the focus.
    pub fn focus_next(&mut self, backward: bool) -> bool {
        let order = sequential_focus_order(&self.dom);
        if order.is_empty() {
            return false;
        }
        let last = order.len() - 1;
        let at = self.focus.and_then(|f| order.iter().position(|n| *n == f));
        let next = match (at, backward) {
            (Some(i), false) => {
                if i == last {
                    0
                } else {
                    i + 1
                }
            }
            (Some(i), true) => {
                if i == 0 {
                    last
                } else {
                    i - 1
                }
            }
            // The element with the focus is not in the order (a negative `tabindex`): go on from its place in the tree.
            (None, _) => match self.focus {
                Some(f) => {
                    let all = self.dom.descendants(self.dom.document());
                    let place = |n: &NodeId| all.iter().position(|x| x == n).unwrap_or(0);
                    let here = place(&f);
                    if backward {
                        order.iter().rposition(|n| place(n) < here).unwrap_or(last)
                    } else {
                        order.iter().position(|n| place(n) > here).unwrap_or(0)
                    }
                }
                None => {
                    if backward {
                        last
                    } else {
                        0
                    }
                }
            },
        };
        let target = order[next];
        self.focus_element(Some(target), true);
        // The keyboard selects the text of a one-line field, so that the next text replaces it.
        if text_control_kind(&self.dom, target).is_some_and(|k| k != TextInputKind::Multiline) {
            let length = self.dom.control_value(target).len();
            self.dom.set_selection(target, 0, length);
        }
        true
    }

    /// The text control that has the focus and that the user can change.
    pub(crate) fn editable_focus(&self) -> Option<NodeId> {
        let n = self.focus?;
        text_control_kind(&self.dom, n)?;
        (!forms::is_disabled(&self.dom, n) && !self.dom.has_attr(n, "readonly")).then_some(n)
    }

    /// The text control that has the focus, for the on-screen keyboard of the host. The result is `None` if no
    /// text control has the focus, or if the user cannot change it. The state is the state at the last `pump`.
    pub fn text_input_state(&self) -> Option<TextInputState> {
        self.input.text_input.clone()
    }

    fn compute_text_input(&mut self) -> Option<TextInputState> {
        let n = self.editable_focus()?;
        let mut kind = text_control_kind(&self.dom, n)?;
        if kind != TextInputKind::Multiline && kind != TextInputKind::Password {
            match self.dom.attr(n, "inputmode").map(str::to_ascii_lowercase).as_deref() {
                // The page has its own keyboard.
                Some("none") => return None,
                Some("numeric" | "decimal") => kind = TextInputKind::Number,
                Some("tel") => kind = TextInputKind::Tel,
                Some("email") => kind = TextInputKind::Email,
                Some("url") => kind = TextInputKind::Url,
                Some("search") => kind = TextInputKind::Search,
                _ => {}
            }
        }
        let enter_key_hint = match self.dom.attr(n, "enterkeyhint").map(str::to_ascii_lowercase).as_deref() {
            Some("enter") => EnterKeyHint::Enter,
            Some("done") => EnterKeyHint::Done,
            Some("go") => EnterKeyHint::Go,
            Some("next") => EnterKeyHint::Next,
            Some("previous") => EnterKeyHint::Previous,
            Some("search") => EnterKeyHint::Search,
            Some("send") => EnterKeyHint::Send,
            _ => match kind {
                TextInputKind::Multiline => EnterKeyHint::Enter,
                TextInputKind::Search => EnterKeyHint::Search,
                _ if forms::form_owner(&self.dom, n).is_some() => EnterKeyHint::Go,
                _ => EnterKeyHint::Done,
            },
        };
        let geom = self.box_of(n)?;
        let caret = self.caret_rect(n).unwrap_or(Rect::new(geom.rect.x, geom.rect.y, 1.0, geom.rect.height));
        let value = self.dom.control_value(n);
        let (anchor, focus) = self.dom.selection(n);
        let clamp = |o: usize| super::edit::floor_boundary(&value, o);
        let selection = (clamp(anchor.min(focus)), clamp(anchor.max(focus)));
        Some(TextInputState { node: n, rect: geom.rect, caret, kind, enter_key_hint, value, selection })
    }

    /// Computes the state for the on-screen keyboard again. Returns true if it changed since the last call.
    pub(crate) fn update_text_input(&mut self) -> bool {
        let state = self.compute_text_input();
        if state == self.input.text_input {
            return false;
        }
        self.input.text_input = state;
        self.events.push(PageEvent::TextInputChanged);
        true
    }
}
