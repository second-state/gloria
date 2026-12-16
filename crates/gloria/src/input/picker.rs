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
use gloria_js::{JsResult, Value, Vm};

/// The largest number of requests for files that the page remembers.
const MAX_FILE_REQUESTS: usize = 16;

/// A file control that asked the host for files. The collector keeps its node, so no other node gets its id while the
/// page remembers the request.
pub(crate) struct FileRequest {
    pub(crate) node: NodeId,
    /// The document that asked (`Core::doc_id`).
    doc: u64,
    /// The page has a new heap since the request: the id can name a node of the new heap.
    pub(crate) old_heap: bool,
}

/// The kind of picker that a control asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// One or more files. The host answers with `Page::set_picked_files`. `accept` is the text of the `accept`
    /// attribute: a list of MIME types and of suffixes with commas between them, as a hint for the picker. The host can give
    /// other files too. Without `multiple`, the control takes one file.
    Files { multiple: bool, accept: String },
}

/// A file that the user selected (`Page::set_picked_files`). The page has no path of the file: the host reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PickedFile {
    /// The name of the file. The page removes each part before the last `/` or `\`.
    pub name: String,
    /// The MIME type, or an empty text if the host does not know it.
    pub mime_type: String,
    /// The time of the last change, in milliseconds since 1970.
    pub last_modified: f64,
    pub bytes: Vec<u8>,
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

/// The files of the host as a list for the bindings: `[name, type, time, buffer]` for each file. The buffers own the
/// bytes of the host.
pub(crate) fn host_files(vm: &mut Vm, files: Vec<PickedFile>) -> JsResult<Value> {
    let mut list = Vec::new();
    for f in files {
        // The type goes into the header of a part of a multipart body, so it has the rule of a Blob object (File API).
        let valid = f.mime_type.bytes().all(|b| (0x20..=0x7E).contains(&b));
        let mime_type = if valid { f.mime_type.to_ascii_lowercase() } else { String::new() };
        let name = f.name.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        let buffer = Value::obj(vm.new_array_buffer_from(f.bytes)?);
        let parts = vec![vm.str(&name), vm.str(&mime_type), Value::num(f.last_modified), buffer];
        list.push(Value::obj(vm.new_array(parts)));
    }
    Ok(Value::obj(vm.new_array(list)))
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

    /// The border box of an element on the screen. The element can be in the document of a frame.
    fn rect_in_page(&mut self, node: NodeId) -> Option<Rect> {
        // A listener that changed the page before the call left no current layout.
        self.update_layout();
        let rect = self.box_of(node)?.rect;
        self.on_screen(rect)
    }

    /// A rectangle of the viewport of the current frame on the screen.
    pub(super) fn on_screen(&mut self, rect: Rect) -> Option<Rect> {
        let mut rect = rect;
        let mut id = self.frame;
        while id != 0 {
            let (element, parent) = self.c.frames.iter().find(|f| f.id == id).map(|f| (f.element, f.parent))?;
            let origin = self.in_frame(parent, |page| {
                page.update_layout();
                page.box_of(element).map(|g| g.content())
            })??;
            rect = rect.translate(origin.x, origin.y);
            id = parent;
        }
        Some(if self.frame == 0 { self.c.view().rect_on_screen(rect) } else { self.in_frame(0, |page| page.c.view().rect_on_screen(rect))? })
    }

    /// The activation behavior of a date field and of a color well: the page asks the host for a picker. The
    /// request needs a user activation of the document: a script alone opens no picker. Returns false if the
    /// element has no picker.
    pub(crate) fn request_picker(&mut self, n: NodeId) -> bool {
        let Some(kind) = self.picker_of(n) else { return false };
        let active = self.c.hosts.clock.now() - self.c.activated <= ACTIVATION_MS;
        // One action of the user opens one picker (HTML Standard, "show the picker": it consumes the activation).
        if active && !self.c.picker_spent && self.open_picker(n, kind) {
            self.c.picker_spent = true;
        }
        true
    }

    /// The kind of the picker of an `input` element.
    fn picker_of(&self, n: NodeId) -> Option<PickerKind> {
        if !self.dom.is_html(n, "input") {
            return None;
        }
        match forms::input_type(&self.dom, n).as_str() {
            "file" => Some(PickerKind::Files {
                multiple: self.dom.has_attr(n, "multiple"),
                accept: self.dom.attr(n, "accept").unwrap_or("").to_string(),
            }),
            ty => picker_kind(ty),
        }
    }

    /// `showPicker()` of an `input` or a `select` element. The native function made the checks and used the action of the
    /// user (`js::window::show_picker`).
    pub(crate) fn show_picker(&mut self, n: NodeId) {
        self.update_layout();
        if let Some(kind) = self.picker_of(n) {
            // The script can change the type of the control after the checks.
            if matches!(kind, PickerKind::Files { .. } | PickerKind::Color) || !crate::frames::foreign_core(&self.dom, &self.c) {
                self.open_picker(n, kind);
            }
        } else if self.dom.is_html(n, "select") && !forms::is_disabled(&self.dom, n) && self.box_of(n).is_some() && !super::controls::is_list_box(self, n) {
            self.open_popup(n);
        }
    }

    /// Asks the host for the picker of a control. Returns false if the control cannot change or has no place.
    fn open_picker(&mut self, n: NodeId, kind: PickerKind) -> bool {
        if !forms::is_mutable(&self.dom, n) {
            return false;
        }
        let files = matches!(kind, PickerKind::Files { .. });
        let value = forms::value(&self.dom, n);
        // A page often hides its file control and calls `click()` from a button. Then the rectangle is empty.
        let rect = self.rect_in_page(n).or(files.then(Rect::default));
        if let Some(rect) = rect {
            if files {
                self.file_requests.retain(|r| r.node != n);
                self.file_requests.truncate(MAX_FILE_REQUESTS - 1);
                self.file_requests.insert(0, FileRequest { node: n, doc: self.c.doc_id, old_heap: false });
            }
            self.events.push(PageEvent::PickerRequested { node: n, kind, value, rect });
        }
        rect.is_some()
    }

    /// Gives a file control the files that the user selected (`PickerKind::Files`). The files replace the old ones, and
    /// the `input` and `change` events fire. An empty list clears the control. The page owns the bytes
    /// after the call. Returns false, and changes nothing, if the control went away or is disabled, if it takes one
    /// file and the list has more, or if the page has no memory for the bytes (`Page::set_blob_limit`; the old files
    /// of the control count until the new ones are there).
    pub fn set_picked_files(&mut self, node: NodeId, files: Vec<PickedFile>) -> bool {
        self.with_file_control(node, |page| page.take_files(node, files)).unwrap_or(false)
    }

    /// Tells a file control that the user closed the picker without a selection: the `cancel` event fires, and the files
    /// stay. Returns false if the control went away.
    pub fn cancel_picker(&mut self, node: NodeId) -> bool {
        self.with_file_control(node, |page| page.dispatch_event(node, DomEvent::new("cancel", true, false))).is_some()
    }

    /// Runs `f` with the document of a file control as the current document. A new document can have a node with the
    /// same id: the answer to the request of an old document must not go to it.
    fn with_file_control<T>(&mut self, node: NodeId, f: impl FnOnce(&mut Page) -> T) -> Option<T> {
        if self.file_requests.iter().any(|r| r.node == node && r.old_heap) {
            return None;
        }
        let asked = self.file_requests.iter().any(|r| r.node == node);
        // A page often makes a file control only for the picker: it is not in the tree.
        if !self.dom.is_html(node, "input") || !(asked || self.dom.is_connected(node)) || forms::input_type(&self.dom, node) != "file" {
            return None;
        }
        let document = self.dom.document_of(node);
        let id = crate::frames::frame_of_document(&self.dom, &self.c, document)?;
        if id != self.frame {
            return self.in_frame(id, |page| page.with_file_control(node, f))?;
        }
        let asked = self.file_requests.iter().find(|r| r.node == node);
        asked.is_none_or(|r| r.doc == self.c.doc_id).then(|| f(self))
    }

    /// Collects the heap if the budget of the Blob objects has no room for the files of the host: the files that the
    /// scripts dropped give their bytes back.
    pub(crate) fn make_blob_room(&mut self, size: usize) {
        if size > self.c.blob_held.room(crate::frames::foreign_document(&self.dom)) {
            self.gc();
        }
    }

    /// Puts files into a file control of the current document.
    pub(crate) fn take_files(&mut self, node: NodeId, files: Vec<PickedFile>) -> bool {
        if forms::is_disabled(&self.dom, node) || (files.len() > 1 && !self.dom.has_attr(node, "multiple")) {
            return false;
        }
        if files.is_empty() && crate::dom::files(&self.dom, node).is_empty() {
            return true;
        }
        self.make_blob_room(files.iter().map(|f| f.bytes.len()).sum());
        let taken = self.task(move |vm| {
            let files = host_files(vm, files)?;
            crate::js::hook(vm, "pickedFiles", &[node.value(), files])
        });
        if taken.is_none() {
            return false;
        }
        self.fire_input_change(node);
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
