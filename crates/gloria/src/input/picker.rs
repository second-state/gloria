//! The date and time types and the color type of `input`: the keys that step a part of a date, the commit of the
//! text of a date field, and the request for a picker of the host.
//!
//! Gloria is a library and has no picker of its own. A date field is a text field: the user can type its value.
//! When the user activates a date field or a color well, the page tells the host (`PageEvent::PickerRequested`).
//! A host that has a picker shows it and gives the value back (`Page::set_picked_value`). A host without a
//! picker ignores the event.

use crate::dom::{DomTree, NodeId};
use crate::forms::{self, number};
use crate::geom::Rect;
use crate::microsyntax as m;
use crate::navigate::PageEvent;
use crate::page::{DomEvent, Page, ACTIVATION_MS};

/// The kind of picker that a control asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerKind {
    /// A date: `2024-02-29`.
    Date,
    /// A month: `2024-02`.
    Month,
    /// A week: `2024-W09`.
    Week,
    /// A time: `13:45`, `13:45:30`, or `13:45:30.5`.
    Time,
    /// A date and a time: `2024-02-29T13:45`.
    DateTimeLocal,
    /// A color: `#rrggbb`.
    Color,
}

/// The kind of picker of an `input` type.
fn picker_kind(ty: &str) -> Option<PickerKind> {
    Some(match ty {
        "date" => PickerKind::Date,
        "month" => PickerKind::Month,
        "week" => PickerKind::Week,
        "time" => PickerKind::Time,
        "datetime-local" => PickerKind::DateTimeLocal,
        "color" => PickerKind::Color,
        _ => return None,
    })
}

/// True for a type whose value is a date or a time that the user types as text.
pub(crate) fn is_date_type(ty: &str) -> bool {
    number::has_number(ty) && ty != "number" && ty != "range"
}

/// The parts of a value of a date type: the byte range of each run of digits.
fn parts(value: &str) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, b) in value.bytes().enumerate() {
        match out.last_mut() {
            Some(last) if b.is_ascii_digit() && last.1 == i => last.1 = i + 1,
            _ if b.is_ascii_digit() => out.push((i, i + 1)),
            _ => {}
        }
    }
    out
}

/// What a part of a value is.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Year,
    Month,
    Day,
    Week,
    Hour,
    Minute,
    Second,
    Fraction,
}

fn part_kinds(ty: &str) -> &'static [Part] {
    use Part::*;
    match ty {
        "date" => &[Year, Month, Day],
        "month" => &[Year, Month],
        "week" => &[Year, Week],
        "time" => &[Hour, Minute, Second, Fraction],
        _ => &[Year, Month, Day, Hour, Minute, Second, Fraction],
    }
}

/// Steps one part of a valid value of a date type by one. A part goes around in its range: the day after the
/// last day of the month is day 1. A new year or month keeps the day in the month. `at` is the index of the part.
fn step_part(ty: &str, value: &str, at: usize, up: bool) -> Option<String> {
    let ranges = parts(value);
    let kinds = part_kinds(ty);
    let kind = *kinds.get(at)?;
    let mut numbers: Vec<u64> = ranges.iter().map(|(a, b)| value[*a..*b].parse().ok()).collect::<Option<_>>()?;
    let of = |numbers: &[u64], k: Part| kinds.iter().position(|x| *x == k).and_then(|i| numbers.get(i).copied());
    let year = of(&numbers, Part::Year).unwrap_or(1);
    let month = of(&numbers, Part::Month).unwrap_or(1) as u32;
    // The first and the last number of the part.
    let (low, high) = match kind {
        Part::Year => (1, 275_760),
        Part::Month => (1, 12),
        Part::Day => (1, u64::from(m::days_in_month(year, month))),
        Part::Week => (1, u64::from(m::weeks_in_year(year))),
        Part::Hour => (0, 23),
        Part::Minute | Part::Second => (0, 59),
        Part::Fraction => (0, 10u64.pow((ranges[at].1 - ranges[at].0) as u32) - 1),
    };
    let v = numbers[at];
    numbers[at] = match (up, kind) {
        // The year does not go around.
        (true, Part::Year) => (v + 1).min(high),
        (false, Part::Year) => v.saturating_sub(1).max(low),
        (true, _) if v >= high => low,
        (true, _) => v + 1,
        (false, _) if v <= low => high,
        (false, _) => v - 1,
    };
    // The day and the week stay in the new year and month.
    let year = of(&numbers, Part::Year).unwrap_or(1);
    let month = of(&numbers, Part::Month).unwrap_or(1) as u32;
    for (i, k) in kinds.iter().enumerate().take(numbers.len()) {
        match k {
            Part::Day => numbers[i] = numbers[i].min(u64::from(m::days_in_month(year, month))),
            Part::Week => numbers[i] = numbers[i].min(u64::from(m::weeks_in_year(year))),
            _ => {}
        }
    }
    // The text between the parts stays, and each part keeps its number of digits.
    let mut out = String::new();
    let mut from = 0;
    for ((a, b), n) in ranges.iter().zip(&numbers) {
        out.push_str(&value[from..*a]);
        out.push_str(&format!("{n:0width$}", width = b - a));
        from = *b;
    }
    out.push_str(&value[from..]);
    Some(out)
}

impl Page {
    /// The default action of the Up key and of the Down key in a date field: the part of the value at the caret
    /// steps by one. Returns false if the control is not a date field with a valid value that the user can change.
    pub(crate) fn date_key(&mut self, n: NodeId, up: bool) -> bool {
        if !self.dom.is_html(n, "input") || self.dom.has_attr(n, "readonly") {
            return false;
        }
        let ty = forms::input_type(&self.dom, n);
        let value = self.dom.control_value(n);
        if !is_date_type(&ty) || number::to_number(&ty, &value).is_none() {
            return false;
        }
        let (_, caret) = self.dom.selection(n);
        let ranges = parts(&value);
        // The part that has the caret, or the first part after the caret, or the last part.
        let at = ranges.iter().position(|(_, end)| caret <= *end).unwrap_or(ranges.len().saturating_sub(1));
        let Some(next) = step_part(&ty, &value, at, up).filter(|next| number::to_number(&ty, next).is_some()) else { return true };
        if next != value {
            let caret = caret.min(next.len());
            self.dom.set_control_value(n, &next);
            self.dom.set_selection(n, caret, caret);
            self.input.blink_start = self.c.hosts.clock.now();
            self.c.paint_dirty = true;
            self.dispatch_event(n, DomEvent::new("input", true, false));
        }
        true
    }

    /// The commit of the text of a date field: the text becomes the value of the control. Text that is not a
    /// value of the type gives the empty value (the value sanitization algorithm).
    pub(crate) fn commit_date_text(&mut self, n: NodeId) {
        if !self.dom.is_html(n, "input") || !is_date_type(&forms::input_type(&self.dom, n)) || !self.dom.has_changed_value(n) {
            return;
        }
        let raw = self.dom.control_value(n);
        let clean = forms::sanitize(&self.dom, n, &raw);
        if clean != raw {
            self.dom.set_control_value(n, &clean);
            self.dom.set_selection(n, clean.len(), clean.len());
            self.c.paint_dirty = true;
        }
    }

    /// The border box of an element in the viewport of the page. The element can be in the document of a frame.
    fn rect_in_page(&mut self, node: NodeId) -> Option<Rect> {
        let mut rect = self.box_of(node)?.rect;
        let mut id = self.frame;
        while id != 0 {
            let (element, parent) = self.c.frames.iter().find(|f| f.id == id).map(|f| (f.element, f.parent))?;
            let origin = self.in_frame(parent, |page| page.box_of(element).map(|g| g.content()))??;
            rect = rect.translate(origin.x, origin.y);
            id = parent;
        }
        Some(rect)
    }

    /// The activation behavior of a date field and of a color well: the page asks the host for a picker. The
    /// request needs a user activation of the document: a script alone opens no picker. Returns false if the
    /// element has no picker.
    pub(crate) fn request_picker(&mut self, n: NodeId) -> bool {
        if !self.dom.is_html(n, "input") {
            return false;
        }
        let ty = forms::input_type(&self.dom, n);
        let Some(kind) = picker_kind(&ty) else { return false };
        let active = self.c.hosts.clock.now() - self.c.activated <= ACTIVATION_MS;
        if !active || forms::is_disabled(&self.dom, n) || (kind != PickerKind::Color && self.dom.has_attr(n, "readonly")) {
            return true;
        }
        let value = forms::value(&self.dom, n);
        if let Some(rect) = self.rect_in_page(n) {
            self.events.push(PageEvent::PickerRequested { node: n, kind, value, rect });
        }
        true
    }

    /// Gives a control the value that the user selected in a picker of the host. `value` has the format of the
    /// type of the control (see `PickerKind`); an empty value clears a date field. The `input` and `change`
    /// events fire if the value changed. Returns false, and changes nothing, if the control went away, if the
    /// user cannot change it, or if the value is not a value of its type.
    pub fn set_picked_value(&mut self, node: NodeId, value: &str) -> bool {
        if !self.dom.is_html(node, "input") || !self.dom.is_connected(node) {
            return false;
        }
        // The control can be in the document of a frame.
        let document = self.dom.document_of(node);
        match crate::frames::frame_of_document(&self.dom, &self.c, document) {
            Some(id) if id != self.frame => return self.in_frame(id, |page| page.set_picked_value(node, value)).unwrap_or(false),
            Some(_) => {}
            None => return false,
        }
        let ty = forms::input_type(&self.dom, node);
        let Some(kind) = picker_kind(&ty) else { return false };
        if forms::is_disabled(&self.dom, node) || (kind != PickerKind::Color && self.dom.has_attr(node, "readonly")) {
            return false;
        }
        let clean = match kind {
            PickerKind::Color => match forms::color_of(value) {
                Some(color) => color,
                None => return false,
            },
            _ if value.is_empty() => String::new(),
            _ => {
                let clean = forms::sanitize(&self.dom, node, value);
                if clean.is_empty() {
                    return false;
                }
                clean
            }
        };
        if clean != forms::value(&self.dom, node) || clean != self.dom.control_value(node) {
            let changed = clean != forms::value(&self.dom, node);
            self.dom.set_control_value(node, &clean);
            self.dom.set_selection(node, clean.len(), clean.len());
            self.c.paint_dirty = true;
            if changed {
                // The page fired the `change` event for this value: the control does not fire it again at its blur.
                if self.dom.document_data().focus == Some(node) {
                    self.input.focus_value = Some(clean);
                }
                self.fire_input_change(node);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::step_part;

    #[test]
    fn a_part_goes_around_in_its_range() {
        for (ty, value, at, up, out) in [
            ("date", "2024-02-29", 2, true, "2024-02-01"),
            ("date", "2024-01-31", 1, true, "2024-02-29"),
            ("date", "2024-02-29", 0, true, "2025-02-28"),
            ("date", "0001-01-01", 0, false, "0001-01-01"),
            ("month", "2024-01", 1, false, "2024-12"),
            ("week", "2020-W53", 0, false, "2019-W52"),
            ("week", "2021-W52", 1, true, "2021-W01"),
            ("time", "00:00", 0, false, "23:00"),
            ("time", "10:59:59.5", 3, false, "10:59:59.4"),
            ("time", "10:59:59.999", 3, true, "10:59:59.000"),
            ("datetime-local", "2024-02-29T23:59", 4, true, "2024-02-29T23:00"),
        ] {
            assert_eq!(step_part(ty, value, at, up).as_deref(), Some(out), "{ty} {value} {at} {up}");
        }
        assert_eq!(step_part("date", "2024-02-29", 3, true), None);
    }
}
