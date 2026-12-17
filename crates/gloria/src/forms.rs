//! Forms: the form owner, disabled controls, radio button groups, the entry list, constraint validation, reset,
//! and submission.
//!
//! HTML Standard, section 4.10. Not implemented: `dirname`, files in a file control (the entry of a file control
//! is an empty file), and the `dialog` method.
//!
//! A form-associated custom element (HTML Standard, section 4.13.7) is a control too: its submission value and its
//! validity come from its `ElementInternals` object (`dom::CustomData`, `js/custom.js`).

pub mod number;

use crate::js;
use crate::page::{Action, Core, DomEvent, EventField, LogLevel};
use crate::dom::{DomTree, Dom, ElementState, FormValue, NodeId, Table};
use crate::input::edit::utf16_len;
use crate::navigate::NavRequest;
use crate::net::form::{build_submission_with, generate_boundary, Entry, EntryValue, FormEnctype, FormFile, FormMethod};
use crate::net::url::{serialize_urlencoded, Url};
use crate::page::Page;
use gloria_js::{JsResult, Vm};

/// The type of an `input` element in ASCII lowercase. An element without the attribute, or with a value that is not
/// a known type, has the type `text`.
/// HTML Standard: `type` is an enumerated attribute, so the value is not trimmed. A value with spaces is not a
/// known type, as for the `type` getter of the bindings.
pub fn input_type(dom: &Dom, n: NodeId) -> String {
    type_state(dom.attr(n, "type"))
}

/// The types of the `input` element (HTML Standard, section 4.10.5).
const INPUT_TYPES: &[&str] = &[
    "hidden", "text", "search", "tel", "url", "email", "password", "date", "month", "week", "time", "datetime-local", "number", "range",
    "color", "checkbox", "radio", "file", "submit", "image", "reset", "button",
];

/// The state of a value of the `type` attribute.
fn type_state(value: Option<&str>) -> String {
    let t = value.unwrap_or("text").to_ascii_lowercase();
    if INPUT_TYPES.contains(&t.as_str()) { t } else { "text".to_string() }
}

/// True for a `select` that shows its options: a list box.
pub(crate) fn is_list_box(dom: &Dom, n: NodeId) -> bool {
    dom.has_attr(n, "multiple") || dom.attr(n, "size").and_then(crate::microsyntax::parse_non_negative_integer).is_some_and(|s| s > 1)
}

/// True for a form-associated custom element: an autonomous custom element whose definition has `formAssociated`.
pub fn is_form_associated(dom: &Dom, n: NodeId) -> bool {
    crate::dom::custom_data(dom, n).is_some_and(|c| c.form_associated)
}

fn is_input_of(dom: &Dom, n: NodeId, types: &[&str]) -> bool {
    dom.is_html(n, "input") && types.contains(&input_type(dom, n).as_str())
}

pub fn is_checkbox(dom: &Dom, n: NodeId) -> bool {
    is_input_of(dom, n, &["checkbox"])
}

pub fn is_radio(dom: &Dom, n: NodeId) -> bool {
    is_input_of(dom, n, &["radio"])
}

/// True for a `button` element, and for an `input` of the types `submit`, `image`, `reset`, and `button`.
pub fn is_button(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, "button") || is_input_of(dom, n, &["submit", "image", "reset", "button"])
}

/// True for a button that submits its form.
pub fn is_submit_button(dom: &Dom, n: NodeId) -> bool {
    if dom.is_html(n, "button") {
        match dom.attr(n, "type").map(|t| t.to_ascii_lowercase()).as_deref() {
            Some("submit") => true,
            Some("reset" | "button") => false,
            // Without a valid type, a button with a command does not submit the form.
            _ => !dom.has_attr(n, "command") && !dom.has_attr(n, "commandfor"),
        }
    } else {
        is_input_of(dom, n, &["submit", "image"])
    }
}

/// True for a button that resets its form.
pub fn is_reset_button(dom: &Dom, n: NodeId) -> bool {
    (dom.is_html(n, "input") || dom.is_html(n, "button")) && dom.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("reset"))
}

/// True for a form control that is disabled: it has the `disabled` attribute, or it is in a disabled `fieldset`
/// and not in the first `legend` of that `fieldset`. An `option` is disabled also if its `optgroup` is disabled.
pub fn is_disabled(dom: &Dom, n: NodeId) -> bool {
    if dom.is_html(n, "option") || dom.is_html(n, "optgroup") {
        return dom.has_attr(n, "disabled")
            || (dom.is_html(n, "option") && dom.parent_element(n).is_some_and(|p| dom.is_html(p, "optgroup") && dom.has_attr(p, "disabled")));
    }
    if !["button", "input", "select", "textarea", "fieldset"].iter().any(|name| dom.is_html(n, name)) && !is_form_associated(dom, n) {
        return false;
    }
    if dom.has_attr(n, "disabled") {
        return true;
    }
    let mut child = n;
    while let Some(p) = dom.parent_element(child) {
        if dom.is_html(p, "fieldset") && dom.has_attr(p, "disabled") {
            let first_legend = dom.children(p).find(|c| dom.is_html(*c, "legend"));
            if first_legend != Some(child) {
                return true;
            }
        }
        child = p;
    }
    false
}

/// The first element of the document with the id. The function reads the table of the ids: the form owner of each
/// form-associated custom element with a `form` attribute is checked for each change of the tree.
/// How the `form` attribute of the elements of the tree of `n` applies (HTML Standard, "reset the form owner").
#[derive(Clone, Copy)]
enum FormAttr {
    /// The tree is not connected: the attribute has no effect.
    Ignored,
    /// The tree is a shadow tree: the attribute names no form of the document, so the element has no form owner.
    NoForm,
    /// The attribute names a form of this document.
    In(NodeId),
}

fn form_attr(dom: &Dom, n: NodeId) -> FormAttr {
    if crate::dom::in_doc(dom, n) {
        FormAttr::In(dom.document_of(n))
    } else if dom.in_document(n) {
        FormAttr::NoForm
    } else {
        FormAttr::Ignored
    }
}

/// The form that the `form` attribute value `id` names in `document`.
fn named_form(dom: &Dom, document: NodeId, id: &str) -> Option<NodeId> {
    dom.element_by_id(document, id).filter(|f| dom.is_html(*f, "form"))
}

/// The form owner of a control: the form that the `form` attribute names if the control is connected, or the
/// nearest `form` ancestor.
pub fn form_owner(dom: &Dom, n: NodeId) -> Option<NodeId> {
    if let Some(id) = dom.attr(n, "form") {
        match form_attr(dom, n) {
            FormAttr::In(document) => return named_form(dom, document, id),
            FormAttr::NoForm => return None,
            FormAttr::Ignored => {}
        }
    }
    let mut cur = dom.parent_element(n);
    while let Some(p) = cur {
        if dom.is_html(p, "form") {
            return Some(p);
        }
        cur = dom.parent_element(p);
    }
    None
}

/// The elements below `top` whose form owner is `owner`, in tree order. `top` is the root of a tree. The result is the same as a filter with
/// `form_owner`, but one walk finds the nearest `form` ancestor of each element: the time does not grow with
/// the depth of the tree for each element.
pub fn owned_by(dom: &Dom, top: NodeId, owner: Option<NodeId>) -> Vec<NodeId> {
    let mut out = Vec::new();
    let attr = form_attr(dom, top);
    // The elements that the `form` attribute values name.
    let mut named: Vec<(&str, Option<NodeId>)> = Vec::new();
    // A node, and the nearest `form` element above it.
    let mut work: Vec<(NodeId, Option<NodeId>)> = vec![(top, None)];
    while let Some((n, form)) = work.pop() {
        if n != top && dom.is_element(n) {
            let own = match (dom.attr(n, "form"), attr) {
                (None, _) | (Some(_), FormAttr::Ignored) => form,
                (Some(_), FormAttr::NoForm) => None,
                (Some(id), FormAttr::In(document)) => match named.iter().find(|(k, _)| *k == id) {
                    Some((_, f)) => *f,
                    None => {
                        let f = named_form(dom, document, id);
                        named.push((id, f));
                        f
                    }
                },
            };
            if own == owner {
                out.push(n);
            }
        }
        let below = if dom.is_html(n, "form") { Some(n) } else { form };
        let at = work.len();
        work.extend(dom.children(n).map(|c| (c, below)));
        work[at..].reverse();
    }
    out
}

/// The elements whose form owner is `form`, in tree order. The walk covers the tree of the form: a form that is not
/// in the document (`new FormData(form)`, `form.reset()`) has its controls too. If the form is in the tree of a
/// document and no element of that tree names the form with its `form` attribute, the walk covers only the
/// form: a script that adds controls and reads `form.elements` must not walk the document for each change.
pub(crate) fn owned_by_form(dom: &Dom, form: NodeId) -> Vec<NodeId> {
    let alone = crate::dom::in_doc(dom, form)
        && dom.element(form).and_then(|e| e.id()).is_none_or(|id| crate::dom::indexed(dom, dom.document_of(form), Table::Form, id).next().is_none());
    owned_by(dom, if alone { form } else { dom.root_of(form) }, Some(form))
}

/// The submittable elements of a form in tree order: `button`, `input`, `select`, `textarea`, and the
/// form-associated custom elements.
pub fn form_controls(dom: &Dom, form: NodeId) -> Vec<NodeId> {
    owned_by_form(dom, form)
        .into_iter()
        .filter(|n| ["button", "input", "select", "textarea"].iter().any(|name| dom.is_html(*n, name)) || is_form_associated(dom, *n))
        .collect()
}

/// The radio button group of a radio button: the radio buttons in the same tree with the same name and the same
/// form owner, in tree order. A radio button without a name is alone in its group.
pub fn radio_group(dom: &Dom, n: NodeId) -> Vec<NodeId> {
    let (mut group, sorted) = group_members(dom, n);
    if !sorted {
        group.sort_by(|a, b| match () {
            _ if a == b => std::cmp::Ordering::Equal,
            _ if crate::js::node::precedes(dom, *a, *b) => std::cmp::Ordering::Less,
            _ => std::cmp::Ordering::Greater,
        });
    }
    group
}

/// The buttons of the radio button group of `n`, and true if they are in tree order. The order of the buttons of a
/// group in a document is not known: a comparison of tree positions can walk a long list of siblings.
fn group_members(dom: &Dom, n: NodeId) -> (Vec<NodeId>, bool) {
    let name = dom.attr(n, "name").unwrap_or("");
    if name.is_empty() {
        return (vec![n], true);
    }
    let owner = form_owner(dom, n);
    let same = |r: NodeId| is_radio(dom, r) && dom.attr(r, "name") == Some(name);
    if crate::dom::in_doc(dom, n) {
        // The table of the names of the document gives the candidates: the search does not walk the document.
        let doc = dom.document_of(n);
        let group = crate::dom::indexed(dom, doc, Table::Name, name).filter(|r| crate::dom::in_doc(dom, *r) && same(*r) && form_owner(dom, *r) == owner).collect();
        (group, false)
    } else {
        (owned_by(dom, dom.root_of(n), owner).into_iter().filter(|r| same(*r)).collect(), true)
    }
}

/// True for each of the two if a button of the radio button group of `n` is required, or is checked.
fn radio_group_has(dom: &Dom, n: NodeId) -> (bool, bool) {
    crate::dom::radio_group_has(dom, n, || {
        let group = group_members(dom, n).0;
        (group.iter().any(|r| dom.has_attr(*r, "required")), group.iter().any(|r| dom.checked(*r)))
    })
}

/// True if `n` is a radio button, and no button of its group is checked.
pub(crate) fn no_radio_checked(dom: &Dom, n: NodeId) -> bool {
    is_radio(dom, n) && !dom.checked(n) && !radio_group_has(dom, n).1
}

/// For each checked radio button in the tree of `n` (`n` included), another button of its group that is not in that
/// tree: the groups that lose their checked button with `n`.
pub(crate) fn groups_without(dom: &Dom, n: NodeId) -> Vec<NodeId> {
    let mut all = vec![n];
    all.extend(dom.descendants(n));
    let checked: Vec<NodeId> = all.iter().copied().filter(|x| dom.checked(*x) && is_radio(dom, *x)).collect();
    if checked.is_empty() {
        return checked;
    }
    let all: std::collections::HashSet<NodeId> = all.into_iter().collect();
    checked.into_iter().filter_map(|x| group_members(dom, x).0.into_iter().find(|r| !all.contains(r))).collect()
}

/// Unchecks the other buttons of the radio button group of `n`. Their dirty checkedness flags do not change
/// (HTML Standard, section 4.10.5.1.18). The order of the buttons has no effect, so the function does not sort them.
pub(crate) fn uncheck_group(dom: &mut Dom, n: NodeId) {
    for other in group_members(dom, n).0 {
        if other != n && dom.checked(other) {
            dom.set_state(other, ElementState::CHECKED, false);
        }
    }
}

/// The default button of a form: its first submit button in tree order.
pub fn default_button(dom: &Dom, form: NodeId) -> Option<NodeId> {
    form_controls(dom, form).into_iter().find(|n| is_submit_button(dom, *n))
}

fn has_datalist_ancestor(dom: &Dom, n: NodeId) -> bool {
    let mut cur = dom.parent_element(n);
    while let Some(p) = cur {
        if dom.is_html(p, "datalist") {
            return true;
        }
        cur = dom.parent_element(p);
    }
    false
}

/// Constructs the entry list of a form (HTML Standard, section 4.10.21.4). `submitter` is the button that submits
/// the form. `point` is the place of the click in an image button.
pub fn entry_list(dom: &Dom, form: NodeId, submitter: Option<NodeId>, point: (i32, i32)) -> Vec<Entry> {
    let mut out = Vec::new();
    for n in form_controls(dom, form) {
        if has_datalist_ancestor(dom, n) || is_disabled(dom, n) {
            continue;
        }
        if is_button(dom, n) && Some(n) != submitter {
            continue;
        }
        // A form-associated custom element adds its submission value (the "entry construction algorithm").
        if let Some(c) = crate::dom::custom_data(dom, n).filter(|c| c.form_associated) {
            match &c.value {
                FormValue::None => {}
                FormValue::One(value) => {
                    if let Some(name) = dom.attr(n, "name").filter(|name| !name.is_empty()) {
                        out.push(Entry { name: name.to_string(), value: value.clone() });
                    }
                }
                FormValue::List(list) => out.extend(list.iter().cloned()),
            }
            continue;
        }
        if (is_checkbox(dom, n) || is_radio(dom, n)) && !dom.checked(n) {
            continue;
        }
        let name = dom.attr(n, "name").unwrap_or("");
        if is_input_of(dom, n, &["image"]) {
            let prefix = if name.is_empty() { String::new() } else { format!("{name}.") };
            out.push(Entry::text(&format!("{prefix}x"), &point.0.to_string()));
            out.push(Entry::text(&format!("{prefix}y"), &point.1.to_string()));
            continue;
        }
        if name.is_empty() {
            continue;
        }
        if dom.is_html(n, "select") {
            for o in dom.select_options(n) {
                if dom.option_selected(o) && !is_disabled(dom, o) {
                    out.push(Entry::text(name, &dom.control_value(o)));
                }
            }
        } else if is_checkbox(dom, n) || is_radio(dom, n) {
            out.push(Entry::text(name, dom.attr(n, "value").unwrap_or("on")));
        } else if is_input_of(dom, n, &["file"]) {
            for f in crate::dom::files(dom, n) {
                let file = FormFile { name: f.name.clone(), content_type: f.content_type.clone(), bytes: Vec::new(), selected: f.object.as_obj().zip(f.buffer.as_obj()) };
                out.push(Entry { name: name.to_string(), value: EntryValue::File(file) });
            }
            if crate::dom::files(dom, n).is_empty() {
                // No file is selected: the entry is an empty file.
                out.push(Entry::file(name, "", "application/octet-stream", &[]));
            }
        } else {
            out.push(Entry::text(name, &value(dom, n)));
        }
    }
    out
}

/// True if the user can change the value of an `input` or a `select` element (HTML Standard, "mutable"). The `readonly`
/// attribute has no effect on the types without a text.
pub(crate) fn is_mutable(dom: &Dom, n: NodeId) -> bool {
    let text = !is_input_of(dom, n, &["hidden", "range", "color", "checkbox", "radio", "file", "submit", "image", "reset", "button"]);
    !is_disabled(dom, n) && !(dom.is_html(n, "input") && text && dom.has_attr(n, "readonly"))
}

/// The bytes of a file of an entry list. The bytes of a `File` object are in the heap.
pub(crate) fn selected_bytes<'a>(dom: &'a Dom, file: &'a FormFile) -> &'a [u8] {
    match file.selected {
        Some((_, buffer)) => dom.array_buffer_slice(gloria_js::Value::obj(buffer)).unwrap_or_default(),
        None => &file.bytes,
    }
}

/// Why a control does not satisfy its constraints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationProblem {
    ValueMissing,
    TypeMismatch,
    BadInput,
    TooShort,
    TooLong,
    RangeUnderflow,
    RangeOverflow,
    /// The value does not match the `pattern` attribute.
    PatternMismatch,
    /// The value is not on a step of the `step` attribute.
    StepMismatch,
    /// A script gave the control a message with `setCustomValidity`.
    CustomError,
}

/// The value of a form control as a script and the entry list see it. The value of an `input` element is the
/// result of the value sanitization algorithm of its type (HTML Standard, section 4.10.5). The text that the user
/// edits can be different: a number control keeps the text that the user typed, also if it is not a number.
pub fn value(dom: &Dom, n: NodeId) -> String {
    if is_input_of(dom, n, &["file"]) {
        // The mode "filename". A page never gets a path: the directory is always the same.
        return crate::dom::files(dom, n).first().map(|f| format!("C:\\fakepath\\{}", f.name)).unwrap_or_default();
    }
    let raw = dom.control_value(n);
    if dom.is_html(n, "input") { sanitize(dom, n, &raw) } else { raw }
}

/// The value sanitization algorithm of the type of an `input` element. The function is idempotent.
/// Not implemented: the `alpha` and `colorspace` attributes of a color control (the value is always `#rrggbb`).
pub fn sanitize(dom: &Dom, n: NodeId, value: &str) -> String {
    sanitize_as(dom, n, &input_type(dom, n), value)
}

/// The value sanitization algorithm of the type `ty`.
fn sanitize_as(dom: &Dom, n: NodeId, ty: &str, value: &str) -> String {
    use crate::microsyntax as m;
    let strip_newlines = |v: &str| v.replace(['\n', '\r'], "");
    match ty {
        "text" | "search" | "tel" | "password" => strip_newlines(value),
        "email" if dom.has_attr(n, "multiple") => value.split(',').map(str::trim_ascii).collect::<Vec<_>>().join(","),
        "email" | "url" => strip_newlines(value).trim_ascii().to_string(),
        "number" if !m::is_valid_float(value) => String::new(),
        "date" if !m::is_valid_date(value) => String::new(),
        "month" if !m::is_valid_month(value) => String::new(),
        "week" if !m::is_valid_week(value) => String::new(),
        "time" if !m::is_valid_time(value) => String::new(),
        "datetime-local" => m::normalize_local_date_time(value).unwrap_or_default(),
        "range" => range_value(dom, n, value),
        "color" => color_value(value),
        _ => value.to_string(),
    }
}

/// The value of a range control: a valid floating-point number, in the range, on a step (HTML Standard, section
/// 4.10.5.1.14). The arithmetic rounds the result to the decimal digits of the step and of the step base, so that
/// `0.3` with the step `0.1` stays `0.3`.
fn range_value(dom: &Dom, n: NodeId, value: &str) -> String {
    use crate::microsyntax::{parse_float, valid_float};
    let attr = |name: &str| dom.attr(n, name).and_then(parse_float);
    let min = attr("min").unwrap_or(0.0);
    let max = attr("max").unwrap_or(100.0);
    let mut v = valid_float(value).unwrap_or(if max < min { min } else { min + (max - min) / 2.0 });
    if v < min {
        v = min;
    }
    if max >= min && v > max {
        v = max;
    }
    // The allowed value step: `any` gives none, and a value that is not a positive number gives the default 1.
    let step = match dom.attr(n, "step") {
        Some(s) if s.eq_ignore_ascii_case("any") => None,
        s => Some(s.and_then(parse_float).filter(|s| *s > 0.0).unwrap_or(1.0)),
    };
    if let Some(step) = step {
        // The step base: the minimum attribute, then the value attribute, then zero.
        let base = attr("min").or_else(|| attr("value")).unwrap_or(0.0);
        // The number of decimal digits that a number needs, or `None` for more than 17.
        let decimals = |x: f64| (0..=17).find(|d| format!("{x:.d$}").parse::<f64>() == Ok(x));
        let digits = decimals(step).zip(decimals(base)).map(|(a, b)| a.max(b));
        let at = |k: f64| -> f64 {
            let x = base + k * step;
            digits.and_then(|d| format!("{x:.d$}").parse().ok()).unwrap_or(x)
        };
        let k = ((v - base) / step).round();
        if at(k) != v {
            // The nearest number on a step; of two, the one nearer to positive infinity.
            let k = ((v - base) / step + 0.5).floor();
            let mut r = at(k);
            if max >= min && r > max {
                r = at(((max - base) / step).floor());
            }
            if r < min {
                r = at(((min - base) / step).ceil());
            }
            if r >= min && (max < min || r <= max) {
                v = r;
            }
        }
    }
    gloria_js::numconv::number_to_string(v + 0.0)
}

/// The value of a color control: the CSS color of the value as `#rrggbb`, or `#000000` if the value is not a
/// color. The alpha is ignored and `currentcolor` is black (HTML Standard, "update a color well control color").
fn color_value(value: &str) -> String {
    color_of(value).unwrap_or_else(|| "#000000".to_string())
}

/// The CSS color of a text as `#rrggbb`, or `None` if the text is not a color.
pub(crate) fn color_of(value: &str) -> Option<String> {
    let mut input = cssparser::ParserInput::new(value);
    let mut parser = cssparser::Parser::new(&mut input);
    let color = crate::css::values::parse_color(&mut parser).ok().filter(|_| parser.expect_exhausted().is_ok())?;
    let c = color.resolve(crate::geom::Color::BLACK);
    Some(format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b))
}

/// The mode of the `value` IDL attribute of a type of `input` (HTML Standard, section 4.10.5.4).
#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueMode {
    /// The value of the element: the value that the user or a script gave, else the `value` attribute.
    Value,
    /// The `value` attribute.
    Default,
    /// The `value` attribute, or "on".
    DefaultOn,
    /// The names of the selected files.
    Filename,
}

fn value_mode(ty: &str) -> ValueMode {
    match ty {
        "hidden" | "submit" | "image" | "reset" | "button" => ValueMode::Default,
        "checkbox" | "radio" => ValueMode::DefaultOn,
        "file" => ValueMode::Filename,
        _ => ValueMode::Value,
    }
}

/// True for a type to which `setRangeText()` applies (HTML Standard, section 4.10.5.6).
fn has_selection(ty: &str) -> bool {
    matches!(ty, "text" | "search" | "url" | "tel" | "password")
}

/// The `type` attribute of an `input` element changed. `old` is the value of the attribute before the change.
/// The steps are those of HTML Standard, section 4.10.5, for a change of the state of the attribute.
/// In the DOM tree, a value of the element (`ElementData::value`) means that the dirty value flag is true. Without
/// it, the value comes from the `value` attribute.
pub(crate) fn type_changed(dom: &mut Dom, n: NodeId, old: Option<&str>) {
    if !dom.is_html(n, "input") {
        return;
    }
    let (from, to) = (type_state(old), input_type(dom, n));
    if from == to {
        return;
    }
    let (was, now) = (value_mode(&from), value_mode(&to));
    crate::dom::set_files(dom, n, Vec::new());
    if was == ValueMode::Value && matches!(now, ValueMode::Default | ValueMode::DefaultOn) {
        // The value of the element goes into the `value` attribute, if it is not empty.
        let value = if dom.has_changed_value(n) {
            dom.control_value(n)
        } else {
            let attr = dom.attr(n, "value").unwrap_or("").to_string();
            sanitize_as(dom, n, &from, &attr)
        };
        if !value.is_empty() {
            dom.set_attr(n, "value", &value);
        }
    } else if was != ValueMode::Value && now == ValueMode::Value {
        // The value comes from the `value` attribute, and the dirty value flag becomes false.
        crate::dom::clear_dirty_value(dom, n);
    } else if was != ValueMode::Filename && now == ValueMode::Filename && dom.has_changed_value(n) {
        // The value becomes empty. A value that comes from the attribute stays: no part of a file control reads it,
        // and the next change to the mode `value` reads the attribute again.
        dom.set_control_value(n, "");
    }
    // The value sanitization algorithm of the new type. A value that comes from the attribute gets it when it is
    // read (`DomTree::control_value`).
    if dom.has_changed_value(n) {
        let raw = dom.control_value(n);
        let clean = sanitize_as(dom, n, &to, &raw);
        if clean != raw {
            dom.set_control_value(n, &clean);
        }
    }
    // A control that becomes a text control has its text entry cursor at the start.
    if !has_selection(&from) && has_selection(&to) {
        dom.set_selection(n, 0, 0);
    }
    // The type change of a radio button: a checked button unchecks the others of its group.
    if to == "radio" {
        crate::dom::radio_changed(dom, n);
    }
}

/// A valid email address of HTML (section 4.10.5.1.5).
fn is_email(text: &str) -> bool {
    let Some((local, domain)) = text.rsplit_once('@') else { return false };
    let atext = |c: char| c.is_ascii_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c);
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    !local.is_empty() && local.chars().all(atext) && domain.split('.').all(label)
}

/// The largest number of bytes of a `pattern` attribute that the page compiles. A longer pattern is ignored.
const MAX_PATTERN_BYTES: usize = 16 * 1024;
/// The steps of the regular expression engine for one match of a pattern. A match that needs more is a match.
const PATTERN_STEPS: u64 = 1_000_000;

/// True if the value does not match the `pattern` attribute (HTML Standard, section 4.10.5.3.6): the pattern is
/// compiled with the flag `v`, and it must match the whole value. A pattern that does not compile is ignored.
/// The function uses the regular expression engine directly: no object of a script takes part.
fn pattern_mismatch(pattern: &str, value: &str) -> bool {
    use gloria_js::regexp::{Flags, Regex};
    use std::rc::Rc;
    thread_local! {
        /// The patterns that the thread compiled last. The cascade asks for each control with a pattern.
        static COMPILED: std::cell::RefCell<Vec<(String, Option<Rc<Regex>>)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    if pattern.len() > MAX_PATTERN_BYTES {
        return false;
    }
    let regex = COMPILED.with_borrow_mut(|list| {
        if let Some(at) = list.iter().position(|(p, _)| p == pattern) {
            return list[at].1.clone();
        }
        let source: Vec<u16> = format!("^(?:{pattern})$").encode_utf16().collect();
        let regex = Regex::new(&source, Flags { unicode_sets: true, ..Flags::default() }).ok().map(Rc::new);
        if list.len() == 8 {
            list.remove(0);
        }
        list.push((pattern.to_string(), regex.clone()));
        regex
    });
    let Some(regex) = regex else { return false };
    let input: Vec<u16> = value.encode_utf16().collect();
    let mut budget = PATTERN_STEPS;
    matches!(regex.exec_at(&input, 0, &mut budget), Ok(None))
}

/// True if an element is a candidate for constraint validation: it is a submittable element that is not barred
/// (HTML Standard, section 4.10.20.1).
pub fn will_validate(dom: &Dom, n: NodeId) -> bool {
    if is_form_associated(dom, n) {
        return !is_barred(dom, n);
    }
    if is_disabled(dom, n) || has_datalist_ancestor(dom, n) {
        return false;
    }
    if dom.is_html(n, "select") {
        return true;
    }
    if dom.is_html(n, "button") {
        return is_submit_button(dom, n);
    }
    if dom.is_html(n, "textarea") {
        return !dom.has_attr(n, "readonly");
    }
    dom.is_html(n, "input") && !dom.has_attr(n, "readonly") && !matches!(input_type(dom, n).as_str(), "hidden" | "button" | "reset")
}

/// Checks the constraints of one control. The result is the first problem and a message for the user, or `None`
/// if the control is valid or if it is barred from constraint validation.
pub fn validate(dom: &Dom, n: NodeId) -> Option<(ValidationProblem, String)> {
    problems(dom, n).into_iter().next()
}

/// The validity of a control for the pseudo-classes `:valid` and `:invalid`: `None` for an element that is not a
/// candidate for constraint validation.
pub fn is_valid(dom: &Dom, n: NodeId) -> Option<bool> {
    will_validate(dom, n).then(|| problems(dom, n).is_empty())
}

/// The state of a control for the pseudo-classes `:in-range` and `:out-of-range`: `None` for an element that
/// is not a candidate for constraint validation or that has no minimum and no maximum.
pub fn in_range(dom: &Dom, n: NodeId) -> Option<bool> {
    if !dom.is_html(n, "input") || !will_validate(dom, n) {
        return None;
    }
    let ty = input_type(dom, n);
    if !number::has_number(&ty) {
        return None;
    }
    let limits = number::limits(dom, n, &ty);
    if !limits.limited() {
        return None;
    }
    let out = number::to_number(&ty, &value(dom, n)).is_some_and(|v| limits.out_of_range(&ty, v) != (false, false));
    Some(!out)
}

/// The constraints that a control does not satisfy, each with a message for the user. The list is empty if the
/// control is valid or if it is barred from constraint validation. The first problem is the one that the page
/// shows.
pub fn problems(dom: &Dom, n: NodeId) -> Vec<(ValidationProblem, String)> {
    use ValidationProblem as V;
    let mut out: Vec<(ValidationProblem, String)> = Vec::new();
    if let Some(c) = crate::dom::custom_data(dom, n).filter(|c| c.form_associated) {
        if !is_barred(dom, n) {
            // The flags in the order of `ValidityState`.
            const PROBLEMS: [ValidationProblem; 10] =
                [V::ValueMissing, V::TypeMismatch, V::PatternMismatch, V::TooLong, V::TooShort, V::RangeUnderflow, V::RangeOverflow, V::StepMismatch, V::BadInput, V::CustomError];
            out.extend(PROBLEMS.iter().enumerate().filter(|(i, _)| c.validity & (1 << i) != 0).map(|(_, p)| (*p, c.message.clone())));
        }
        return out;
    }
    if !will_validate(dom, n) || dom.is_html(n, "button") {
        return out;
    }
    let is_select = dom.is_html(n, "select");
    let ty = if is_select || dom.is_html(n, "textarea") { String::new() } else { input_type(dom, n) };
    if let Some(message) = dom.custom_validity(n) {
        out.push((V::CustomError, message.to_string()));
    }
    let required = dom.has_attr(n, "required");
    if is_select {
        let options = dom.select_options(n);
        let shown = crate::dom::options::selected(dom, n);
        // The first option with an empty value is the placeholder label option of a drop-down list.
        let only_placeholder = !dom.has_attr(n, "multiple") && shown == options.first().copied() && shown.is_some_and(|o| dom.control_value(o).is_empty());
        if required && (shown.is_none() || only_placeholder) {
            out.push((V::ValueMissing, "Select an item in the list.".to_string()));
        }
        return out;
    }
    match ty.as_str() {
        "checkbox" => {
            if required && !dom.checked(n) {
                out.push((V::ValueMissing, "Check this box to continue.".to_string()));
            }
            return out;
        }
        "radio" => {
            if radio_group_has(dom, n) == (true, false) {
                out.push((V::ValueMissing, "Select one of these options.".to_string()));
            }
            return out;
        }
        "file" => {
            if required && crate::dom::files(dom, n).is_empty() {
                out.push((V::ValueMissing, "Select a file.".to_string()));
            }
            return out;
        }
        // A range control and a color control always have a valid value.
        "range" | "color" | "submit" | "image" => return out,
        _ => {}
    }
    let value = value(dom, n);
    if value.is_empty() {
        // The text of a control that is not a value of its type gives the empty value and bad input.
        if number::has_number(&ty) && dom.has_changed_value(n) && !dom.control_value(n).is_empty() {
            out.push((V::BadInput, if ty == "number" { "Enter a number." } else { "Enter a valid value." }.to_string()));
        } else if required {
            out.push((V::ValueMissing, "Fill in this field.".to_string()));
        }
        return out;
    }
    match ty.as_str() {
        "email" => {
            let valid = if dom.has_attr(n, "multiple") { value.split(',').all(|part| is_email(part.trim_ascii())) } else { is_email(&value) };
            if !valid {
                out.push((V::TypeMismatch, "Enter an email address.".to_string()));
            }
        }
        "url" => {
            if Url::parse(value.trim_ascii(), None).is_err() {
                out.push((V::TypeMismatch, "Enter a URL.".to_string()));
            }
        }
        _ if number::has_number(&ty) => match number::to_number(&ty, &value) {
            None => out.push((V::BadInput, "Enter a valid value.".to_string())),
            Some(v) => {
                let limits = number::limits(dom, n, &ty);
                let text = |v: f64| number::to_text(&ty, v);
                let (under, over) = limits.out_of_range(&ty, v);
                if let Some(min) = limits.min.and_then(text).filter(|_| under) {
                    out.push((V::RangeUnderflow, format!("The value must be {min} or more.")));
                }
                if let Some(max) = limits.max.and_then(text).filter(|_| over) {
                    out.push((V::RangeOverflow, format!("The value must be {max} or less.")));
                }
                if let Some((low, high)) = limits.step_mismatch(v) {
                    // A number on a step that is outside of the range is not a value that the user can enter.
                    let near: Vec<String> = [low, high].into_iter().filter(|x| limits.out_of_range(&ty, *x) == (false, false)).filter_map(text).collect();
                    out.push((
                        V::StepMismatch,
                        match &near[..] {
                            [a, b] => format!("Enter a valid value. The two nearest values are {a} and {b}."),
                            [a] => format!("Enter a valid value. The nearest value is {a}."),
                            _ => "Enter a valid value.".to_string(),
                        },
                    ));
                }
            }
        },
        _ => {}
    }
    let is_text = matches!(ty.as_str(), "text" | "search" | "tel" | "url" | "email" | "password");
    if let Some(pattern) = dom.attr(n, "pattern").filter(|_| is_text) {
        let mismatch = if ty == "email" && dom.has_attr(n, "multiple") {
            value.split(',').any(|part| pattern_mismatch(pattern, part.trim_ascii()))
        } else {
            pattern_mismatch(pattern, &value)
        };
        if mismatch {
            out.push((V::PatternMismatch, "Match the requested format.".to_string()));
        }
    }
    // The length limits apply only to a value that the user changed.
    if dom.has_user_value(n) && (is_text || ty.is_empty()) {
        let length = utf16_len(&value);
        let limit = |name: &str| dom.attr(n, name).and_then(crate::microsyntax::parse_non_negative_integer).map(|v| v as usize);
        if let Some(min) = limit("minlength").filter(|min| length < *min) {
            out.push((V::TooShort, format!("Use {min} characters or more. The text has {length} now.")));
        }
        if let Some(max) = limit("maxlength").filter(|max| length > *max) {
            out.push((V::TooLong, format!("Use {max} characters or less. The text has {length} now.")));
        }
    }
    out
}

/// True if a form-associated custom element is barred from constraint validation: it is disabled, it has the
/// `readonly` attribute, or it is in a `datalist`.
pub(crate) fn is_barred(dom: &Dom, n: NodeId) -> bool {
    is_disabled(dom, n) || dom.has_attr(n, "readonly") || has_datalist_ancestor(dom, n)
}

/// The validation anchor of a form-associated custom element (`setValidity`), if it is still a shadow-including
/// descendant of the element. A script can move the anchor after `setValidity`, also into another document: then
/// the element gets the focus and the message.
pub(crate) fn validation_anchor(dom: &Dom, el: NodeId) -> Option<NodeId> {
    let anchor = crate::dom::custom_data(dom, el)?.anchor?;
    let mut cur = dom.composed_parent(anchor);
    while let Some(n) = cur {
        if n == el {
            return Some(anchor);
        }
        cur = dom.composed_parent(n);
    }
    None
}

/// The form-associated custom elements of a form, in tree order.
pub(crate) fn form_associated_controls(dom: &Dom, form: NodeId) -> Vec<NodeId> {
    form_controls(dom, form).into_iter().filter(|n| is_form_associated(dom, *n)).collect()
}

/// The first control of a form that is not valid, with its problem and a message.
pub fn first_invalid(dom: &Dom, form: NodeId) -> Option<(NodeId, ValidationProblem, String)> {
    form_controls(dom, form).into_iter().find_map(|n| validate(dom, n).map(|(p, m)| (n, p, m)))
}

/// Resets the controls of a form: each value, checkedness, and selectedness comes from the content again.
/// A form-associated custom element resets itself in its `formResetCallback`: the page queues the callbacks
/// (`js::queue_form_resets`).
pub fn reset(dom: &mut Dom, form: NodeId) {
    for n in form_controls(dom, form) {
        dom.set_state(n, ElementState::USER_VALIDITY, false);
        if is_form_associated(dom, n) {
            continue;
        }
        if dom.is_html(n, "select") {
            for o in dom.select_options(n) {
                dom.reset_control_value(o);
            }
            crate::dom::options::settle(dom, n, false);
        } else {
            // The reset algorithm of `input` and `textarea` (HTML Standard, sections 4.10.5 and 4.10.11): the dirty
            // flags become false, and the value and the checkedness come from the attributes. The value of an
            // `input` gets the value sanitization algorithm when it is read (`DomTree::control_value`).
            dom.reset_control_value(n);
            dom.set_selection(n, 0, 0);
        }
    }
}

impl Page {
    /// The control that stopped the last form submission, and the message for the user. The page paints the message
    /// below the control until the next key or pointer press.
    pub fn validation_message(&self) -> Option<(NodeId, &str)> {
        self.input.validation.as_ref().map(|(n, m)| (*n, m.as_str()))
    }

    pub(crate) fn clear_validation(&mut self) {
        if self.input.validation.take().is_some() {
            self.c.paint_dirty = true;
        }
    }

    /// Resets a form. This is the activation behavior of a reset button.
    pub fn reset_form(&mut self, form: NodeId) {
        // A listener of the `reset` event can cancel the reset.
        if !self.dispatch_event(form, DomEvent::new("reset", true, true)) || !self.dom.is_connected(form) {
            return;
        }
        reset(&mut self.dom, form);
        self.input.composition = None;
        self.c.paint_dirty = true;
        // The `formResetCallback` reactions run in a task: they are scripts of the page. The bindings reset the
        // `output` elements: they keep the default value overrides.
        let in_script = |n: &NodeId| is_form_associated(&self.dom, *n) || self.dom.is_html(*n, "output");
        if owned_by_form(&self.dom, form).iter().any(in_script) && self.c.is_here() {
            self.task(move |vm| crate::js::queue_form_resets(vm, form));
        }
    }

    /// Implicit submission: the Enter key in a one-line text control submits the form. The default button does it.
    /// A form without a submit button submits only if it has one text control.
    pub(crate) fn implicit_submission(&mut self, control: NodeId) {
        let Some(form) = form_owner(&self.dom, control) else { return };
        match default_button(&self.dom, form) {
            Some(button) => {
                if !is_disabled(&self.dom, button) {
                    // The `click` event of the button fires. Its activation behavior submits the form.
                    self.click_element(button);
                }
            }
            None => {
                let fields = form_controls(&self.dom, form)
                    .into_iter()
                    .filter(|n| crate::input::text_control_kind(&self.dom, *n).is_some() && !self.dom.is_html(*n, "textarea"))
                    .count();
                if fields <= 1 {
                    self.submit_form(form, None);
                }
            }
        }
    }

    /// Submits a form: validates the controls, constructs the entry list, and navigates the page.
    /// `submitter` is the button that the user activated. If a control is not valid, the page does not navigate:
    /// the control gets the focus and `validation_message` gives the message.
    pub fn submit_form(&mut self, form: NodeId, submitter: Option<NodeId>) {
        // The place of the click in an image button, relative to its box.
        let point = submitter
            .and_then(|s| self.box_of(s))
            .zip(self.input.last_down)
            .map(|(geom, (_, at, _))| ((at.x - geom.rect.x).round() as i32, (at.y - geom.rect.y).round() as i32))
            .filter(|(x, y)| *x >= 0 && *y >= 0)
            .unwrap_or((0, 0));
        // A listener can remove the two elements, and the collector can run before the next step.
        let nodes: Vec<NodeId> = submitter.into_iter().chain([form]).collect();
        self.holding(&nodes, |page| page.task(move |vm| submit(vm, form, submitter, point, true, true)));
        self.run_later();
    }

    /// Gives a control the focus and shows a validation message below it.
    pub(crate) fn show_validation(&mut self, node: NodeId, message: String) {
        self.focus_element(Some(node), true);
        self.input.validation = Some((node, message));
        self.c.paint_dirty = true;
    }
}

/// Submits a form (HTML Standard, "submit"). With `request`, the controls are validated and the form gets the event
/// `submit`, as `requestSubmit()` and a button do. The entry list and the URL come from the form as it is now: a script
/// often removes the form or clears a password after the call. The page navigates later (`Action::Send`).
/// `checkpoint`: no script is on the stack, so the microtasks run after each listener.
pub(crate) fn submit(vm: &mut Vm, form: NodeId, submitter: Option<NodeId>, point: (i32, i32), request: bool, checkpoint: bool) -> JsResult<()> {
    if !vm.is_connected(form) || js::net::constructing(vm, form) {
        return Ok(());
    }
    let Some(c) = js::core(vm) else { return Ok(()) };
    if c.sandbox.forms {
        c.log(LogLevel::Warn, "The sandbox attribute of the frame does not allow a form submission.".to_string());
        return Ok(());
    }
    if request {
        // The form submits nothing while its own events run ("firing submission events"). The state ends with its task,
        // because the page can stop a listener.
        let now = (form, c.task_number);
        if c.submitting.contains(&now) {
            return Ok(());
        }
        c.submitting.retain(|(_, task)| *task == now.1);
        c.submitting.push(now);
        let goes = submission_events(vm, form, submitter, checkpoint);
        if let Some(c) = js::core(vm) {
            c.submitting.retain(|s| *s != now);
        }
        if !goes? || !vm.is_connected(form) {
            return Ok(());
        }
    }
    let submitter = submitter.filter(|s| !request || vm.is_connected(*s));
    // Without a script on the stack, the action is an action of the user.
    let out = send_form(vm, form, submitter, point, checkpoint);
    vm.document_data_mut().form_files.clear();
    out
}

/// Validates the controls of a form, and dispatches the event `submit`. The result is false if the form does not submit.
fn submission_events(vm: &mut Vm, form: NodeId, submitter: Option<NodeId>, checkpoint: bool) -> JsResult<bool> {
    let no_validate = vm.has_attr(form, "novalidate") || submitter.is_some_and(|s| vm.has_attr(s, "formnovalidate"));
    // Also without the validation (HTML Standard, section 4.10.22.3, step 6).
    let controls = form_controls(vm, form);
    for n in &controls {
        vm.set_state(*n, ElementState::USER_VALIDITY, true);
    }
    if !no_validate {
        let invalid: Vec<_> = controls.into_iter().filter_map(|n| validate(vm, n).map(|(problem, message)| (n, problem, message))).collect();
        if !invalid.is_empty() {
            // Each control gets the event. A listener can cancel the message of the page. The form does not submit.
            let mut shown = None;
            for (node, problem, message) in invalid {
                if js::events::fire(vm, node.value(), "Event", "invalid", false, true, checkpoint)? && shown.is_none() && vm.is_connected(node) {
                    shown = Some(Action::ReportValidity(node, Some(problem), message));
                }
            }
            if let Some(c) = js::core(vm) {
                c.actions.extend(shown);
            }
            return Ok(false);
        }
    }
    // A listener of the `submit` event can cancel the submission.
    let event = DomEvent::new("submit", true, true).interface("SubmitEvent").with("submitter", EventField::Node(submitter));
    let init = event.init(vm);
    js::events::fire_with(vm, form.value(), event.interface, &event.kind, init, checkpoint)
}

/// Constructs the entry list of a form and its request.
fn send_form(vm: &mut Vm, form: NodeId, submitter: Option<NodeId>, point: (i32, i32), user: bool) -> JsResult<()> {
    // The entry list, after the listeners of `formdata` changed it. A form that constructs its list already sends
    // nothing, and the same is true for a form that a listener removed.
    let Some(entries) = js::net::construct_entries(vm, form, submitter, point)? else { return Ok(()) };
    if !vm.is_connected(form) {
        return Ok(());
    }
    // The method `dialog` closes the dialog around the form, and it sends nothing. The result is the value of
    // the button.
    let method = submitter.and_then(|s| vm.attr(s, "formmethod")).or_else(|| vm.attr(form, "method"));
    if method.is_some_and(|m| m.eq_ignore_ascii_case("dialog")) {
        let dialog = std::iter::successors(vm.parent_element(form), |n| vm.parent_element(*n)).find(|n| vm.is_html(*n, "dialog"));
        let Some(dialog) = dialog.filter(|d| vm.has_attr(*d, "open")) else { return Ok(()) };
        let result = match submitter {
            Some(s) if vm.is_html(s, "input") && vm.attr(s, "type").is_some_and(|t| t.eq_ignore_ascii_case("image")) => Some(format!("{},{}", point.0, point.1)),
            Some(s) => vm.attr(s, "value").map(str::to_string),
            None => None,
        };
        let result = js::opt_str(vm, result.as_deref());
        return js::hook(vm, "closeDialog", &[dialog.value(), result, js::nv(submitter)]).map(|_| ());
    }
    let own = js::with_core(vm, |dom, c| {
        let mut own = false;
        if let Some(mut request) = form_request(dom, c, form, submitter, &entries) {
            request.start = crate::navigate::NavStart { source: submitter.or(Some(form)), user, post: request.method.eq_ignore_ascii_case("POST"), ..Default::default() };
            let target = submitter.and_then(|s| dom.attr(s, "formtarget")).or_else(|| dom.attr(form, "target")).unwrap_or("").to_string();
            let target = crate::frames::target_frame(dom, c, &target);
            // A new submission takes the place of an older one of the form that waits (HTML Standard, "plan to navigate").
            let older = c.older_actions;
            if let Some(at) = c.actions.iter().skip(older).position(|a| matches!(a, Action::Send { form: f, .. } if *f == form)) {
                c.actions.remove(older + at);
            }
            own = target.is_none_or(|id| id == c.frame_id);
            c.actions.push_back(Action::Send { form, target, request: Box::new(request) });
        }
        own
    });
    if own == Some(true) {
        js::hook(vm, "formSent", &[])?;
    }
    Ok(())
}

/// The request of a submission. `None`: the page has no memory for it.
fn form_request(dom: &Dom, c: &mut Core, form: NodeId, submitter: Option<NodeId>, entries: &[Entry]) -> Option<NavRequest> {
    // Many controls can have the same files, so the body can be much larger than the files. It counts in the budget
    // of the messages, as the bodies of the other requests do.
    let foreign = crate::frames::foreign_core(dom, c);
    let memory = c.workers.memory.clone();
    let size: usize = entries.iter().map(|e| e.name.len() + match &e.value {
        EntryValue::Text(text) => text.len(),
        EntryValue::File(f) => f.name.len() + selected_bytes(dom, f).len(),
    }).fold(0, usize::saturating_add);
    let refuse = |c: &mut Core| {
        c.log(LogLevel::Error, "The page has no memory for the body of the form (Page::set_message_limit).".to_string());
        None
    };
    if size > memory.room(foreign) {
        return refuse(c);
    }
    let attr = |own: &str, of_form: &str| submitter.and_then(|s| dom.attr(s, own)).or_else(|| dom.attr(form, of_form));
    let action = attr("formaction", "action").filter(|a| !a.is_empty());
    let action = match action {
        Some(a) => crate::navigate::resolve(&c.base_url, a),
        None => c.url.clone(),
    };
    let method = attr("formmethod", "method").and_then(FormMethod::from_attribute).unwrap_or(FormMethod::Get);
    let enctype = FormEnctype::from_attribute(attr("formenctype", "enctype").unwrap_or(""));

    let mut request = match Url::parse(&action, None) {
        Ok(url) => {
            let boundary = generate_boundary(&mut || c.random());
            let mut submission = build_submission_with(&url, method, enctype, entries, &boundary, &|file| selected_bytes(dom, file));
            // A document in a legacy encoding submits its entries in that encoding. `multipart/form-data` and
            // `text/plain` stay UTF-8.
            let pairs = crate::net::form::name_value_pairs(entries);
            if let Some(text) = crate::net::encoding::urlencoded_legacy(&pairs, c.encoding) {
                match &mut submission.body {
                    Some(body) if enctype == FormEnctype::Urlencoded => body.bytes = text.into_bytes(),
                    Some(_) => {}
                    None if matches!(url.scheme(), "http" | "https") => submission.url.set_query(Some(&text)),
                    None => {}
                }
            }
            let mut request = NavRequest::get(&submission.url.href());
            if let Some(body) = submission.body {
                request.method = "POST".to_string();
                request.content_type = Some(body.content_type);
                request.body = body.bytes;
            }
            request
        }
        // A path of a local file is not a URL: the entries go into a query, and the reference backend reads the file.
        Err(_) => {
            let pairs = crate::net::form::name_value_pairs(entries);
            let path = action.split(['?', '#']).next().unwrap_or("");
            NavRequest::get(&format!("{path}?{}", serialize_urlencoded(&pairs)))
        }
    };
    // A script can submit many forms in one task, and each request waits: the URL counts too.
    let Some(held) = crate::budget::Charge::take(&memory, request.url.len() + request.body.len(), foreign) else { return refuse(c) };
    request.held = Some(std::rc::Rc::new(held));
    // `form-action` of the document decides about the URL and about its redirects.
    request.client = (!c.csp.is_empty() || c.csp.upgrades()).then(|| c.client(true));
    Some(request)
}
