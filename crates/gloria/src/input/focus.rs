//! The focus: the focusable areas, sequential focus navigation, labels, and the state for the on-screen keyboard.
//!
//! HTML Standard, section 6.6 "Focus". An element with `contenteditable` is not a focusable area in this round.

use super::{text_control_kind, EnterKeyHint, TextInputKind, TextInputState};
use crate::dom::{DomTree, Dom, ElementState, NodeId};
use crate::forms;
use crate::geom::Rect;
use crate::navigate::PageEvent;
use crate::page::Page;
use crate::layout::fragment::{BoxContent, Fragment};
use crate::style::{Display, ReadingFlow, Visibility};
use crate::svg::inline::Copies;
use std::collections::{HashMap, HashSet};

/// The value of the `tabindex` attribute, if the rules for parsing integers give a number in the range of `i32`.
fn tab_index(dom: &Dom, n: NodeId) -> Option<i32> {
    crate::microsyntax::parse_integer(dom.attr(n, "tabindex")?).and_then(|v| i32::try_from(v).ok())
}

/// True for a `summary` that is the first `summary` child of a `details` element.
pub(crate) fn is_details_summary(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, "summary")
        && dom.parent_element(n).is_some_and(|p| dom.is_html(p, "details") && dom.children(p).find(|c| dom.is_html(*c, "summary")) == Some(n))
}

/// True for a `details` element without a `summary` child. It shows a summary of the user agent, which has no
/// element: a click on that summary has the `details` element as its target.
pub(crate) fn has_default_summary(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, "details") && !dom.children(n).any(|c| dom.is_html(c, "summary"))
}

/// True if the element can get the focus: it has a box or a drawing shows it, it is not disabled, and it is a link,
/// a form control, the `summary` of a `details`, or an element with `tabindex`.
pub fn is_focusable(dom: &Dom, n: NodeId) -> bool {
    is_focusable_with(dom, n, &mut Copies::one())
}

fn is_focusable_with(dom: &Dom, n: NodeId, copies: &mut Copies) -> bool {
    if !dom.is_element(n) || forms::is_disabled(dom, n) || crate::toplayer::is_inert(dom, n) {
        return false;
    }
    if dom.style(n).is_some_and(|s| s.visibility != Visibility::Visible) {
        return false;
    }
    // A link in an editing host is text: its host gets the focus.
    let native = (crate::navigate::link_href(dom, n).is_some() && !crate::editing::is_editable(dom, n))
        || dom.is_html(n, "button")
        || dom.is_html(n, "iframe")
        || dom.is_html(n, "select")
        || dom.is_html(n, "textarea")
        || (dom.is_html(n, "input") && !dom.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("hidden")))
        || super::media::has_bar(dom, n)
        || is_details_summary(dom, n)
        || copies.link(dom, n).is_some();
    // An editing host is focusable (HTML Standard, "focusable area").
    (native || tab_index(dom, n).is_some() || crate::editing::editing_host(dom, n) == Some(n)) && (dom.layout_rect(n).is_some() || crate::svg::inline::rendered(dom, n))
}

/// The order in which the containers with `reading-flow` show their items: the place of each item, and of each element
/// with `display: contents` around an item, in its container.
type Reading = HashMap<NodeId, usize>;

/// The reading order of the items that the layout found (CSS Display 4, section 3). `None`: no element has `reading-flow`.
fn reading(dom: &Dom, fragment: Option<&Fragment>) -> Option<Reading> {
    if !dom.flat_descendants(dom.document()).into_iter().any(|n| dom.style(n).is_some_and(|s| s.reading_flow != ReadingFlow::Normal)) {
        return None;
    }
    let mut out = Reading::new();
    let mut todo: Vec<&Fragment> = fragment.into_iter().collect();
    while let Some(f) = todo.pop() {
        if let Some(BoxContent::Gaps(gaps)) = f.as_box().map(|b| &b.content) {
            for (i, item) in gaps.reading.iter().enumerate() {
                // The first item in an element with `display: contents` gives the place of the element.
                let mut at = Some(*item);
                while let Some(n) = at {
                    if n != *item && dom.style(n).is_none_or(|s| s.display != Display::Contents) || out.contains_key(&n) {
                        break;
                    }
                    out.insert(n, i);
                    at = dom.flat_parent_element(n);
                }
            }
        }
        todo.extend(&f.children);
    }
    Some(out)
}

/// The elements of the document in the order of the flat tree, with the children of each container with `reading-flow` in
/// its order. The second part of an item is true in such a container: a positive `tabindex` has no effect there.
fn reading_descendants(dom: &Dom, reading: &Reading) -> Vec<(NodeId, bool)> {
    let mut out = Vec::new();
    // Each node with two facts about the container that orders it: there is one, and it orders its children.
    let mut todo = vec![(dom.document(), false, false)];
    while let Some((n, inside, ordered)) = todo.pop() {
        if n != dom.document() {
            out.push((n, inside));
        }
        let style = dom.style(n);
        let orders = style.is_some_and(|s| match s.display {
            // The element has no box: its children are the items of the container.
            Display::Contents => ordered,
            Display::Flex | Display::InlineFlex => matches!(s.reading_flow, ReadingFlow::SourceOrder | ReadingFlow::FlexVisual | ReadingFlow::FlexFlow),
            Display::Grid | Display::InlineGrid => {
                matches!(s.reading_flow, ReadingFlow::SourceOrder | ReadingFlow::GridRows | ReadingFlow::GridColumns | ReadingFlow::GridOrder)
            }
            _ => s.reading_flow == ReadingFlow::SourceOrder,
        });
        let mut children: Vec<NodeId> = dom.flat_children(n).collect();
        if orders {
            children.sort_by_key(|c| (dom.style(*c).map_or(0, |s| s.reading_order), reading.get(c).copied().unwrap_or(usize::MAX)));
        }
        todo.extend(children.into_iter().rev().map(|c| (c, inside || orders, orders)));
    }
    out
}

/// The elements that the Tab key visits, in order: first the elements with a positive `tabindex` in the order of
/// the numbers, then the other focusable elements in tree order. An element with a negative `tabindex` is not in
/// the list. Of the radio buttons of one group, only the checked one is in the list, or the first one.
/// The elements of a popover that a button opened come after that button. The function does not know the layout, so it does
/// not follow `reading-flow`: the Tab key does.
pub fn sequential_focus_order(dom: &Dom) -> Vec<NodeId> {
    focus_order(dom, None)
}

fn focus_order(dom: &Dom, fragment: Option<&Fragment>) -> Vec<NodeId> {
    let mut positive: Vec<(i32, NodeId)> = Vec::new();
    let mut rest = Vec::new();
    // The order of the flat tree: the elements of a shadow tree are at the place of their host.
    let mut copies = Copies::many();
    let all = match fragment.and_then(|f| reading(dom, Some(f))) {
        Some(reading) => reading_descendants(dom, &reading),
        None => dom.flat_descendants(dom.document()).into_iter().map(|n| (n, false)).collect(),
    };
    for (n, inside) in all {
        if !is_focusable_with(dom, n, &mut copies) {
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
            Some(i) if i > 0 && !inside => positive.push((i, n)),
            _ => rest.push(n),
        }
    }
    for (popover, source) in dom.document_data().top.sources() {
        let below: HashSet<NodeId> = dom.flat_descendants(popover).into_iter().collect();
        let inside = |n: &NodeId| *n == popover || below.contains(n);
        if inside(&source) || !rest.contains(&source) {
            continue;
        }
        let (moved, mut others): (Vec<NodeId>, Vec<NodeId>) = rest.into_iter().partition(inside);
        let at = others.iter().position(|n| *n == source).map_or(others.len(), |i| i + 1);
        others.splice(at..at, moved);
        rest = others;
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
        // The `for` attribute names an element of the tree of the label.
        Some(id) => dom
            .descendants(dom.root_of(label))
            .into_iter()
            .find(|n| dom.element(*n).is_some_and(|e| e.id() == Some(id)))
            .filter(|n| is_labelable(dom, *n)),
        None => dom.descendants(label).into_iter().find(|n| is_labelable(dom, *n)),
    }
}

impl Page {
    /// The element that has the focus.
    pub fn focused(&self) -> Option<NodeId> {
        self.dom.document_data().focus
    }

    /// The nearest element that can get the focus: the element or one of its ancestors.
    pub(crate) fn focus_target(&self, from: NodeId) -> Option<NodeId> {
        let mut cur = Some(from);
        while let Some(n) = cur {
            if is_focusable(&self.dom, n) {
                return Some(n);
            }
            // A host with `delegatesFocus` gives the focus to the first element of its shadow tree that can have it.
            if self.dom.shadow_root(n).is_some_and(|r| self.dom.shadow_data(r).is_some_and(|d| d.delegates_focus)) {
                if let Some(to) = crate::js::events::focus_target(&self.dom, n) {
                    return Some(to);
                }
            }
            cur = self.dom.flat_parent_element(n);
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
            cur = self.dom.flat_parent_element(n);
        }
        None
    }

    /// Moves the focus to an element, or removes the focus (`None`). `ring` tells whether the element shows a
    /// focus ring (`:focus-visible`): true for the keyboard, and for a text control in each case.
    pub fn focus_element(&mut self, node: Option<NodeId>, ring: bool) {
        if self.dom.document_data().focus != node {
            // The `change` event of a text control that the user changed fires before its `blur` event.
            self.fire_pending_change();
            // The focus moves in a task: the `blur`, `focusout`, `focus`, and `focusin` events fire there.
            // After the task, `sync_focus` does the work of the page for the new focus.
            if let Some(n) = node {
                self.dom.document_data_mut().pinned.push(n);
            }
            self.task(move |vm| crate::js::events::set_focus(vm, node, true, false));
        }
        if let Some(n) = node.filter(|n| self.dom.document_data().focus == Some(*n)) {
            self.dom.set_state(n, ElementState::FOCUS_VISIBLE, ring);
        }
    }

    /// Moves the focus for a press at a place on the screen. The user sees this place already, so the view does not go to the
    /// start of a large element or frame. A text control comes into the view: the on-screen keyboard can cover it.
    pub(crate) fn focus_by_press(&mut self, node: Option<NodeId>, ring: bool) {
        self.focus_element(node, ring);
        if node.is_some_and(|n| self.dom.document_data().focus == Some(n) && text_control_kind(&self.dom, n).is_none()) {
            self.input.reveal_focus = false;
        }
    }

    /// The work of the page after the focus moved. The user or a script (`focus()`, `blur()`) moved it.
    pub(crate) fn sync_focus(&mut self) {
        let now = self.dom.document_data().focus;
        let script = std::mem::take(&mut self.c.script_focus);
        if now == self.input.focus_seen {
            return;
        }
        let old = std::mem::replace(&mut self.input.focus_seen, now);
        // The composition belongs to the old control. Its text is not in the value: it goes away.
        self.input.composition = None;
        if let Some(old) = old {
            self.dom.set_state(old, ElementState::FOCUS_VISIBLE, false);
        }
        if self.input.popup.as_ref().is_some_and(|p| Some(p.select) != now) {
            self.close_popup();
        }
        self.input.drag = None;
        self.input.column = None;
        self.input.focus_value = now.map(|n| self.dom.control_value(n));
        if now.is_some() {
            // `focus()` of a script scrolled already, or the script did not want it.
            self.input.reveal_focus = !script;
            // A text control always shows its caret in its own box.
            self.input.reveal_caret = !script || self.editable_focus().is_some();
        }
        self.input.blink_start = self.c.hosts.clock.now();
        self.c.paint_dirty = true;
    }

    /// Dispatches the `change` event of the text control with the focus, if the user changed its value after it
    /// got the focus or after the last `change` event.
    pub(crate) fn fire_pending_change(&mut self) {
        let Some(n) = self.dom.document_data().focus else { return };
        if text_control_kind(&self.dom, n).is_none() {
            return;
        }
        // The text of a date field becomes its value now.
        self.commit_date_text(n);
        let value = self.dom.control_value(n);
        if self.input.focus_value.as_deref().is_some_and(|v| v != value) {
            self.input.focus_value = Some(value);
            self.dom.set_state(n, ElementState::USER_VALIDITY, true);
            self.dispatch_event(n, crate::page::DomEvent::new("change", true, false));
        }
    }

    /// Sequential focus navigation: moves the focus to the next element of the order, or to the element before
    /// (`backward`). After the last element comes the first one. Returns false if no element can get the focus.
    pub fn focus_next(&mut self, backward: bool) -> bool {
        self.focus_next_step(backward, 0)
    }

    /// `tries` counts the frames without an element for the focus that this call went through.
    fn focus_next_step(&mut self, backward: bool, tries: u32) -> bool {
        let order = focus_order(&self.dom, self.c.fragment.as_ref());
        let at = self.dom.document_data().focus.and_then(|f| order.iter().position(|n| *n == f));
        // In the document of a frame, the step after the last element goes back to the document around the frame.
        let leaves = match (at, backward) {
            (Some(i), false) => i + 1 == order.len(),
            (Some(i), true) => i == 0,
            (None, _) => order.is_empty(),
        };
        if self.frame != 0 && leaves {
            self.focus_element(None, false);
            self.tab_out = Some(backward);
            return true;
        }
        if order.is_empty() {
            return false;
        }
        let last = order.len() - 1;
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
            (None, _) => match self.dom.document_data().focus {
                Some(f) => {
                    let all = self.dom.flat_descendants(self.dom.document());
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
        // An `iframe` element: the focus goes to the first element of its document, or to the last one.
        if let Some((frame, _)) = self.focused_frame().filter(|(_, element)| *element == target) {
            self.in_frame(frame, |page| {
                page.focus_element(None, false);
                page.focus_next_step(backward, 0);
            });
            if let Some(backward) = self.tab_out.take() {
                // The document of the frame has no element for the focus.
                return tries < 16 && self.focus_next_step(backward, tries + 1);
            }
            return true;
        }
        // The keyboard selects the text of a one-line field, so that the next text replaces it.
        if text_control_kind(&self.dom, target).is_some_and(|k| k != TextInputKind::Multiline) {
            let length = self.dom.control_value(target).len();
            self.dom.set_selection(target, 0, length);
            // The element can have the focus already: then the focus did not ask for the paint.
            self.c.paint_dirty = true;
        }
        true
    }

    /// The text control that has the focus and that the user can change.
    pub(crate) fn editable_focus(&self) -> Option<NodeId> {
        let n = self.dom.document_data().focus?;
        text_control_kind(&self.dom, n)?;
        (!forms::is_disabled(&self.dom, n) && !self.dom.has_attr(n, "readonly")).then_some(n)
    }

    /// The text control that has the focus, for the on-screen keyboard of the host. The result is `None` if no
    /// text control has the focus, or if the user cannot change it. The state is the state at the last `pump`.
    pub fn text_input_state(&self) -> Option<TextInputState> {
        self.input.text_input.clone()
    }

    pub(crate) fn compute_text_input(&mut self) -> Option<TextInputState> {
        let Some(n) = self.editable_focus() else { return self.rich_text_input() };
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
        let mut state = self.text_input_in_frames();
        if let Some(state) = &mut state {
            let view = self.c.view();
            (state.rect, state.caret) = (view.rect_on_screen(state.rect), view.rect_on_screen(state.caret));
        }
        if state == self.input.text_input {
            return false;
        }
        self.input.text_input = state;
        self.events.push(PageEvent::TextInputChanged);
        true
    }
}
