//! The activation of controls: check boxes, radio buttons, buttons, links, labels, `select`, and `details`.
//! Also the overlay of the page: the list of a drop-down `select` and the message of the form validation.

use super::focus::is_details_summary;
use super::{labeled_control, text_control_kind, Popup};
use crate::dom::{DomTree, ElementState, NodeId};
use crate::font::font_of;
use crate::forms;
use crate::geom::{Color, Edges, Point, Radii, Rect};
use crate::host::{FontId, FontQuery};
use crate::page::{Key, Modifiers, Page};
use crate::paint::{BorderStyle, DisplayItem};

/// One row of the open list of a `select`: an option, or the label of an option group.
struct PopupRow {
    label: String,
    /// The index of the option. A label of an option group has none.
    option: Option<usize>,
    /// True if the user can select the option.
    enabled: bool,
    /// True for an option of an option group: its label starts to the right.
    grouped: bool,
}

impl PopupLayout {
    /// The index of the row of an option.
    fn row_of(&self, option: usize) -> Option<usize> {
        self.rows.iter().position(|r| r.option == Some(option))
    }
}

/// The geometry of the open list of a `select`, in the viewport.
struct PopupLayout {
    rect: Rect,
    row: f32,
    rows: Vec<PopupRow>,
    font: FontId,
    /// The font of the label of an option group.
    bold: FontId,
    size: f32,
    ascent: f32,
    descent: f32,
}

const POPUP_PAD: f32 = 8.0;
/// The distance that the label of an option of an option group starts to the right in the open list.
const GROUP_INDENT: f32 = 12.0;

pub(crate) fn is_list_box(page: &Page, select: NodeId) -> bool {
    let dom = &page.dom;
    dom.has_attr(select, "multiple") || dom.attr(select, "size").and_then(crate::microsyntax::parse_non_negative_integer).is_some_and(|s| s > 1)
}

impl Page {
    /// The activation behavior of a click: the nearest element with an activation behavior, from the target up,
    /// does its action. `handle_event` calls this after the `click` event, and only if no listener cancels it.
    pub fn activate(&mut self, target: NodeId) {
        // The summary of the user agent (`has_default_summary`). A click on a child element of the `details`
        // element does not come here: the dispatch of the event gives only the target of the click.
        if super::focus::has_default_summary(&self.dom, target) {
            self.toggle_details(target);
            return;
        }
        let mut cur = Some(target);
        while let Some(n) = cur {
            if self.activate_element(n) {
                return;
            }
            cur = self.dom.flat_parent_element(n);
        }
    }

    /// Opens a `details` element that is closed, and closes one that is open. The `toggle` event fires in a later
    /// task (`dom::details_after_open`).
    fn toggle_details(&mut self, details: NodeId) {
        if self.dom.has_attr(details, "open") {
            self.dom.remove_attr(details, "open");
        } else {
            self.dom.set_attr(details, "open", "");
        }
        // The task tells the prelude that an event waits.
        self.task(|_| Ok(()));
    }

    /// Does the activation behavior of one element. Returns false if the element has none.
    fn activate_element(&mut self, n: NodeId) -> bool {
        let dom = &self.dom;
        if forms::is_disabled(dom, n) {
            return true;
        }
        if dom.is_html(n, "input") || dom.is_html(n, "button") {
            if forms::is_checkbox(dom, n) {
                let on = dom.checked(n);
                self.dom.set_checked(n, !on);
                self.fire_input_change(n);
            } else if forms::is_radio(dom, n) {
                self.check_radio(n);
            } else if forms::is_submit_button(dom, n) {
                if let Some(form) = forms::form_owner(dom, n) {
                    self.submit_form(form, Some(n));
                }
            } else if forms::is_reset_button(dom, n) {
                if let Some(form) = forms::form_owner(dom, n) {
                    self.reset_form(form);
                }
            } else {
                // A date field and a color well ask the host for a picker.
                self.request_picker(n);
            }
            return true;
        }
        if dom.is_html(n, "select") || dom.is_html(n, "textarea") || dom.is_html(n, "option") {
            return true;
        }
        if crate::media::is_media(dom, n) {
            return self.media_click(n);
        }
        if crate::navigate::link_href(dom, n).is_some() {
            // A click in an editing host puts the caret into the text of the link.
            if !crate::editing::is_editable(dom, n) {
                self.follow_link(n);
            }
            return true;
        }
        if is_details_summary(dom, n) {
            if let Some(details) = dom.parent_element(n) {
                self.toggle_details(details);
            }
            return true;
        }
        if dom.is_html(n, "label") {
            if let Some(control) = labeled_control(dom, n).filter(|c| !forms::is_disabled(dom, *c)) {
                let ring = text_control_kind(dom, control).is_some();
                self.focus_element(Some(control), ring);
                if text_control_kind(&self.dom, control).is_none() {
                    // The label gives its control a `click` event. The activation behavior of the control runs after it.
                    self.click_element(control);
                }
            }
            return true;
        }
        false
    }

    /// Checks a radio button. The other buttons of its group lose their checkedness.
    fn check_radio(&mut self, n: NodeId) {
        let was = self.dom.checked(n);
        for other in forms::radio_group(&self.dom, n) {
            self.dom.set_checked(other, other == n);
        }
        if !was {
            self.fire_input_change(n);
        }
    }

    /// The default action of a pointer press on an element, apart from the focus: a drop-down `select` opens or
    /// closes its list, and an option of a list box becomes selected.
    pub(crate) fn control_pointer_down(&mut self, target: NodeId) {
        let mut option = None;
        let mut cur = Some(target);
        while let Some(n) = cur {
            if self.dom.is_html(n, "option") {
                option = Some(n);
            }
            if self.dom.is_html(n, "select") {
                if forms::is_disabled(&self.dom, n) {
                    return;
                }
                if !is_list_box(self, n) {
                    self.open_popup(n);
                } else if let Some(o) = option.filter(|o| !forms::is_disabled(&self.dom, *o)) {
                    let before = self.dom.select_options(n).iter().map(|x| self.dom.option_selected(*x)).collect::<Vec<_>>();
                    if self.dom.has_attr(n, "multiple") {
                        // The pointer has no modifier keys: a press changes the selectedness of one option.
                        let on = self.dom.option_selected(o);
                        self.dom.set_option_selected(o, !on);
                    } else {
                        let index = self.dom.select_options(n).iter().position(|x| *x == o);
                        self.dom.set_selected_index(n, index);
                    }
                    if before != self.dom.select_options(n).iter().map(|x| self.dom.option_selected(*x)).collect::<Vec<_>>() {
                        self.fire_input_change(n);
                    }
                }
                return;
            }
            cur = self.dom.flat_parent_element(n);
        }
    }

    pub(crate) fn open_popup(&mut self, select: NodeId) {
        if self.dom.select_options(select).is_empty() {
            return;
        }
        let highlighted = self.dom.selected_index(select);
        self.close_popup();
        self.input.popup = Some(Popup { select, highlighted, scroll: 0.0, pressed: false });
        self.dom.set_state(select, ElementState::PICKER_OPEN, true);
        self.reveal_popup_row();
        self.c.paint_dirty = true;
    }

    pub(crate) fn close_popup(&mut self) {
        if let Some(popup) = self.input.popup.take() {
            self.dom.set_state(popup.select, ElementState::PICKER_OPEN, false);
            self.c.paint_dirty = true;
        }
    }

    /// Makes the highlighted option of the open list the selected option of the `select`, and closes the list.
    fn commit_popup(&mut self) {
        if let Some(popup) = self.input.popup.take() {
            self.dom.set_state(popup.select, ElementState::PICKER_OPEN, false);
            if popup.highlighted.is_some() && popup.highlighted != self.dom.selected_index(popup.select) {
                self.dom.set_selected_index(popup.select, popup.highlighted);
                self.c.paint_dirty = true;
                self.fire_input_change(popup.select);
            }
            self.c.paint_dirty = true;
        }
    }

    /// The index of the next option that the user can select, from `from` in the direction `step`.
    fn next_option(&self, select: NodeId, from: Option<usize>, step: i32) -> Option<usize> {
        let options = self.dom.select_options(select);
        let mut i = match from {
            Some(i) => i as i32 + step,
            None if step > 0 => 0,
            None => options.len() as i32 - 1,
        };
        while i >= 0 && (i as usize) < options.len() {
            if !forms::is_disabled(&self.dom, options[i as usize]) {
                return Some(i as usize);
            }
            i += step;
        }
        None
    }

    fn popup_layout(&mut self) -> Option<PopupLayout> {
        let select = self.input.popup.as_ref()?.select;
        let geom = self.box_of(select)?;
        let style = self.dom.style(select)?.clone();
        let mut rows = Vec::new();
        let mut group = None;
        for (i, o) in self.dom.select_options(select).into_iter().enumerate() {
            // The label of an option group is a row before the first option of the group.
            let parent = self.dom.parent(o).filter(|p| self.dom.is_html(*p, "optgroup"));
            if let Some(g) = parent.filter(|g| group != Some(*g)) {
                let label = self.dom.attr(g, "label").unwrap_or_default().to_string();
                rows.push(PopupRow { label, option: None, enabled: false, grouped: false });
            }
            group = parent;
            let label = match self.dom.attr(o, "label") {
                Some(l) => l.to_string(),
                None => self.dom.text_content(o).split_ascii_whitespace().collect::<Vec<_>>().join(" "),
            };
            rows.push(PopupRow { label, option: Some(i), enabled: !forms::is_disabled(&self.dom, o), grouped: parent.is_some() });
        }
        let host = self.c.hosts.text.get_mut().as_mut();
        let font = font_of(host, &style);
        let bold = host.font(&FontQuery { families: &style.font_family, weight: 700, italic: false, web_fonts: &[] });
        let size = style.font_size;
        let m = host.metrics(font, size);
        // A row has the height of a touch target.
        let row = (m.ascent + m.descent + 10.0).max(28.0).round();
        let widest = rows
            .iter()
            .map(|r| host.measure(if r.option.is_some() { font } else { bold }, size, &r.label) + if r.grouped { GROUP_INDENT } else { 0.0 })
            .fold(0.0, f32::max);
        let view = self.c.view().rect;
        let width = (widest + 2.0 * POPUP_PAD).max(geom.rect.width).min(view.width).max(40.0);
        let below = view.bottom() - geom.rect.bottom() - 4.0;
        let above = geom.rect.y - view.y - 4.0;
        let wanted = rows.len() as f32 * row + 2.0;
        let (y, height) = if wanted <= below || below >= above {
            (geom.rect.bottom() + 1.0, wanted.min(below.max(row + 2.0)))
        } else {
            let h = wanted.min(above.max(row + 2.0));
            (geom.rect.y - 1.0 - h, h)
        };
        let x = geom.rect.x.min(view.right() - width).max(view.x);
        Some(PopupLayout { rect: Rect::new(x, y, width, height), row, rows, font, bold, size, ascent: m.ascent, descent: m.descent })
    }

    /// Scrolls the open list so that the highlighted option shows.
    fn reveal_popup_row(&mut self) {
        let Some(layout) = self.popup_layout() else { return };
        let Some(popup) = &mut self.input.popup else { return };
        let inner = layout.rect.height - 2.0;
        if let Some(i) = popup.highlighted.and_then(|i| layout.row_of(i)) {
            let top = i as f32 * layout.row;
            if top < popup.scroll {
                popup.scroll = top;
            } else if top + layout.row > popup.scroll + inner {
                popup.scroll = top + layout.row - inner;
            }
        }
        popup.scroll = popup.scroll.clamp(0.0, (layout.rows.len() as f32 * layout.row - inner).max(0.0));
    }

    /// The index of the option of the open list at a point, if the point is in the list.
    fn popup_row_at(&mut self, x: f32, y: f32) -> Option<Option<usize>> {
        let layout = self.popup_layout()?;
        if !layout.rect.contains(x, y) {
            return None;
        }
        let scroll = self.input.popup.as_ref()?.scroll;
        let i = ((y - layout.rect.y - 1.0 + scroll) / layout.row).floor();
        Some(if i >= 0.0 { layout.rows.get(i as usize).filter(|r| r.enabled).and_then(|r| r.option) } else { None })
    }

    /// A pointer press while the list of a `select` is open. A press in the list highlights an option. A press at
    /// another place closes the list and does nothing more. Returns true if the list was open.
    pub(crate) fn popup_pointer_down(&mut self, x: f32, y: f32) -> bool {
        if self.input.popup.is_none() {
            return false;
        }
        match self.popup_row_at(x, y) {
            Some(row) => {
                if let Some(popup) = &mut self.input.popup {
                    popup.pressed = true;
                    if row.is_some() {
                        popup.highlighted = row;
                    }
                }
                self.c.paint_dirty = true;
            }
            None => self.close_popup(),
        }
        true
    }

    pub(crate) fn popup_pointer_move(&mut self, x: f32, y: f32) -> bool {
        if self.input.popup.is_none() {
            return false;
        }
        if let Some(Some(row)) = self.popup_row_at(x, y) {
            if let Some(popup) = &mut self.input.popup {
                if popup.highlighted != Some(row) {
                    popup.highlighted = Some(row);
                    self.c.paint_dirty = true;
                }
            }
        }
        true
    }

    /// A pointer release while the list is open: a release in the list after a press in the list selects the option.
    pub(crate) fn popup_pointer_up(&mut self, x: f32, y: f32) -> bool {
        let Some(popup) = &mut self.input.popup else { return false };
        let pressed = std::mem::take(&mut popup.pressed);
        if pressed {
            if let Some(Some(row)) = self.popup_row_at(x, y) {
                if let Some(popup) = &mut self.input.popup {
                    popup.highlighted = Some(row);
                }
                self.commit_popup();
            }
        }
        pressed
    }

    /// A key while the list is open. Returns true if the list was open.
    pub(crate) fn popup_key(&mut self, key: &Key) -> bool {
        let Some(popup) = &self.input.popup else { return false };
        let (select, at) = (popup.select, popup.highlighted);
        let to = match key {
            Key::ArrowDown => self.next_option(select, at, 1),
            Key::ArrowUp => self.next_option(select, at, -1),
            Key::Home | Key::PageUp => self.next_option(select, None, 1),
            Key::End | Key::PageDown => self.next_option(select, None, -1),
            Key::Enter | Key::Space => {
                self.commit_popup();
                return true;
            }
            Key::Escape => {
                self.close_popup();
                return true;
            }
            Key::Tab => {
                self.commit_popup();
                return false;
            }
            _ => return true,
        };
        if let (Some(to), Some(popup)) = (to, &mut self.input.popup) {
            popup.highlighted = Some(to);
            self.reveal_popup_row();
            self.c.paint_dirty = true;
        }
        true
    }

    /// The wheel over the open list scrolls the list.
    pub(crate) fn popup_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if self.input.popup.is_none() {
            return false;
        }
        let Some(layout) = self.popup_layout() else { return false };
        if layout.rect.contains(x, y) {
            if let Some(popup) = &mut self.input.popup {
                let max = (layout.rows.len() as f32 * layout.row - (layout.rect.height - 2.0)).max(0.0);
                popup.scroll = (popup.scroll + dy).clamp(0.0, max);
                self.c.paint_dirty = true;
            }
        }
        true
    }

    /// The default action of a key for a control that is not a text control. Returns true if the control used the key.
    pub(crate) fn control_key(&mut self, n: NodeId, key: &Key, m: Modifiers) -> bool {
        if self.slider_key(n, key) || (!m.ctrl && !m.alt && !m.meta && self.media_key(n, key)) {
            return true;
        }
        let dom = &self.dom;
        let press = matches!(key, Key::Enter | Key::Space);
        if forms::is_checkbox(dom, n) {
            if *key == Key::Space {
                self.click_element(n);
                return true;
            }
        } else if forms::is_radio(dom, n) {
            let step = match key {
                Key::Space => {
                    self.click_element(n);
                    return true;
                }
                Key::ArrowDown | Key::ArrowRight => 1,
                Key::ArrowUp | Key::ArrowLeft => -1,
                _ => return false,
            };
            // The arrows move the checkedness and the focus to the next button of the group.
            let group: Vec<NodeId> = forms::radio_group(dom, n).into_iter().filter(|r| !forms::is_disabled(dom, *r)).collect();
            if let Some(i) = group.iter().position(|r| *r == n) {
                let next = group[(i as i32 + step).rem_euclid(group.len() as i32) as usize];
                self.check_radio(next);
                self.focus_element(Some(next), true);
            }
            return true;
        } else if dom.is_html(n, "select") {
            let list_box = is_list_box(self, n);
            let at = self.dom.selected_index(n);
            let to = match key {
                Key::Enter | Key::Space if !list_box => {
                    self.open_popup(n);
                    return true;
                }
                Key::ArrowDown if m.alt && !list_box => {
                    self.open_popup(n);
                    return true;
                }
                Key::ArrowDown | Key::ArrowRight => self.next_option(n, at, 1),
                Key::ArrowUp | Key::ArrowLeft => self.next_option(n, at, -1),
                Key::Home => self.next_option(n, None, 1),
                Key::End => self.next_option(n, None, -1),
                _ => return false,
            };
            if to.is_some() && to != at {
                self.dom.set_selected_index(n, to);
                self.fire_input_change(n);
            }
            return true;
        } else if ((forms::is_button(dom, n) || is_details_summary(dom, n) || forms::input_type(dom, n) == "color" && dom.is_html(n, "input")) && press)
            || (crate::navigate::link_href(dom, n).is_some() && *key == Key::Enter)
        {
            self.click_element(n);
            return true;
        } else if let Some(link) = (*key == Key::Enter).then(|| crate::svg::inline::Copies::one().link(dom, n)).flatten() {
            self.dom.document_data_mut().copied_link = Some((n, link));
            self.click_element(n);
            self.dom.document_data_mut().copied_link = None;
            return true;
        }
        false
    }

    /// Makes the display items that are above the document: the list of a `select` and the validation message.
    /// The coordinates are those of the viewport.
    pub(crate) fn paint_overlay(&mut self, out: &mut Vec<DisplayItem>) {
        // The colors are the ones of the color scheme of the control: the surface, the text, and the border.
        let colors = |dark: bool| match dark {
            false => (Color::WHITE, Color::BLACK, Color::rgb(0x76, 0x76, 0x76)),
            true => (Color::rgb(0x3b, 0x3b, 0x3b), Color::WHITE, Color::rgb(0x85, 0x85, 0x85)),
        };
        let shadow = |rect: Rect, radii: Radii| DisplayItem::Shadow {
            rect,
            radii,
            offset: Point::new(0.0, 2.0),
            blur: 8.0,
            spread: 0.0,
            color: Color { r: 0, g: 0, b: 0, a: 0x40 },
            inset: false,
        };
        if let Some(layout) = self.popup_layout() {
            let (highlighted, scroll) = self.input.popup.as_ref().map_or((None, 0.0), |p| (p.highlighted, p.scroll));
            let rect = layout.rect;
            let select = self.input.popup.as_ref().map(|p| p.select);
            let (surface, ink, border) = colors(select.and_then(|n| self.dom.style(n)).is_some_and(|s| s.inherited.dark));
            out.push(shadow(rect, Radii::ZERO));
            out.push(DisplayItem::Rect { rect, color: surface, radii: Radii::ZERO });
            let inner = rect.inset(&Edges::new(1.0, 1.0, 1.0, 1.0));
            out.push(DisplayItem::PushClip { rect: inner, radii: Radii::ZERO });
            for (i, row) in layout.rows.iter().enumerate() {
                let label = &row.label;
                let y = inner.y + i as f32 * layout.row - scroll;
                if y + layout.row < inner.y || y > inner.bottom() {
                    continue;
                }
                let on = row.option.is_some() && highlighted == row.option;
                if on {
                    out.push(DisplayItem::Rect {
                        rect: Rect::new(inner.x, y, inner.width, layout.row),
                        color: Color { r: 0x1a, g: 0x73, b: 0xe8, a: 0xff },
                        radii: Radii::ZERO,
                    });
                }
                if label.chars().all(gloria_js::unicode::is_white_space) {
                    continue;
                }
                let color = match (on, row.enabled || row.option.is_none()) {
                    (true, _) => Color::WHITE,
                    (false, true) => ink,
                    (false, false) => Color { r: 0x9a, g: 0x9a, b: 0x9a, a: 0xff },
                };
                let font = if row.option.is_some() { layout.font } else { layout.bold };
                let indent = if row.grouped { GROUP_INDENT } else { 0.0 };
                let origin = Point::new(inner.x + POPUP_PAD - 1.0 + indent, y + (layout.row - layout.ascent - layout.descent) / 2.0 + layout.ascent);
                super::text::push_line(out, self.c.hosts.text.get_mut().as_mut(), font, layout.size, label, origin, color);
            }
            out.push(DisplayItem::PopClip);
            out.push(DisplayItem::Border { rect, widths: Edges::new(1.0, 1.0, 1.0, 1.0), colors: [border; 4], styles: [BorderStyle::Solid; 4], radii: Radii::ZERO });
        }

        let Some((node, message)) = self.input.validation.clone() else { return };
        let Some(geom) = self.box_of(node) else { return };
        let Some(style) = self.dom.style(node).cloned() else { return };
        let host = self.c.hosts.text.get_mut().as_mut();
        let font = font_of(host, &style);
        let size = 13.0;
        let m = host.metrics(font, size);
        let text_width = host.measure(font, size, &message);
        let (pad_x, pad_y) = (10.0, 7.0);
        let width = text_width + 2.0 * pad_x;
        let height = m.ascent + m.descent + 2.0 * pad_y;
        let view = self.c.view().rect;
        let x = geom.rect.x.min(view.right() - 4.0 - width).max(view.x + 4.0);
        let below = geom.rect.bottom() + 6.0;
        let y = if below + height <= view.bottom() || geom.rect.y - 6.0 - height < view.y { below } else { geom.rect.y - 6.0 - height };
        let rect = Rect::new(x, y, width, height);
        let radii = Radii([(4.0, 4.0); 4]);
        out.push(shadow(rect, radii));
        let dark = style.inherited.dark;
        let (surface, _, border) = colors(dark);
        out.push(DisplayItem::Rect { rect, color: surface, radii });
        // A bar in the color of a warning at the left side.
        out.push(DisplayItem::Rect { rect: Rect::new(x, y, 4.0, height), color: Color { r: 0xf2, g: 0x99, b: 0x00, a: 0xff }, radii: Radii([(4.0, 4.0), (0.0, 0.0), (0.0, 0.0), (4.0, 4.0)]) });
        out.push(DisplayItem::Border { rect, widths: Edges::new(1.0, 1.0, 1.0, 1.0), colors: [border; 4], styles: [BorderStyle::Solid; 4], radii });
        let color = if dark { Color::WHITE } else { Color::rgb(0x20, 0x21, 0x24) };
        super::text::push_line(out, self.c.hosts.text.get_mut().as_mut(), font, size, &message, Point::new(x + pad_x, y + pad_y + m.ascent), color);
    }
}
