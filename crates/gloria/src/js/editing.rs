//! The native functions of `editing.js` and of `Selection`: the selection of a document, the clipboard events,
//! and the editing commands.

use super::{arg, hook, string, with_core, R};
use crate::dom::{DomTree, NodeId, NodeKind, Pos};
use crate::editing::commands::{self, Format, Snapshot};
use crate::editing::format::{self, Command, Valued};
use crate::editing::geom::{Grain, Map, Way};
use crate::editing;
use gloria_js::heap::WEC;
use gloria_js::{JsResult, ObjId, Value, Vm};
use std::cmp::Ordering;

fn doc_arg(vm: &mut Vm, v: Value) -> JsResult<NodeId> {
    match NodeId::from_value(vm, v).filter(|n| vm.kind(*n) == NodeKind::Document) {
        Some(n) => Ok(n),
        None => vm.type_err("The argument is not a Document"),
    }
}

/// The offset of a boundary point in the units of the DOM: UTF-16 code units in a text node.
pub(crate) fn to_units(vm: &Vm, pos: Pos) -> usize {
    match vm.text(pos.node) {
        Some(text) => {
            let mut at = pos.offset.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            text[..at].encode_utf16().count()
        }
        None => pos.offset,
    }
}

/// The boundary point of a node and an offset in the units of the DOM.
pub(crate) fn from_units(vm: &Vm, node: NodeId, units: usize) -> Pos {
    match vm.text(node) {
        Some(text) => {
            let mut seen = 0;
            for (i, c) in text.char_indices() {
                if seen >= units {
                    return Pos::new(node, i);
                }
                seen += c.len_utf16();
            }
            Pos::new(node, text.len())
        }
        None => Pos::new(node, units.min(vm.node_length(node))),
    }
}

/// `$.selEpoch(document)`: a number that changes with each change of the selection of the document.
fn sel_epoch(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    Ok(Value::num(vm.doc_data(doc).selection_epoch as f64))
}

/// `$.selGet(document)`: `[anchorNode, anchorOffset, focusNode, focusOffset]`, or null.
fn sel_get(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let Some((anchor, focus)) = vm.selection_of(doc) else { return Ok(Value::NULL) };
    let values = vec![anchor.node.value(), Value::num(to_units(vm, anchor) as f64), focus.node.value(), Value::num(to_units(vm, focus) as f64)];
    Ok(Value::obj(vm.new_array(values)))
}

/// `$.selSet(document, anchorNode, anchorOffset, focusNode, focusOffset)`: sets the selection of the document.
/// A null node removes the selection. Returns false if a node is not in the document: then the document has
/// no selection.
fn sel_set(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let (Some(a), Some(f)) = (NodeId::from_value(vm, arg(args, 1)), NodeId::from_value(vm, arg(args, 3))) else {
        vm.set_selection_of(doc, None);
        return Ok(Value::TRUE);
    };
    let (ao, fo) = (vm.to_number(arg(args, 2))?, vm.to_number(arg(args, 4))?);
    let ok = [a, f].iter().all(|n| vm.is_connected(*n) && vm.document_of(*n) == doc) && vm.doc_data(doc).shown;
    let to = ok.then(|| (from_units(vm, a, ao.max(0.0) as usize), from_units(vm, f, fo.max(0.0) as usize)));
    vm.set_selection_of(doc, to);
    Ok(Value::bool(ok))
}

/// `$.caretAt(x, y)`: `[node, offset]` for the boundary point that is nearest to a point of the viewport, or null. The
/// node of a text control is the control, with an offset in its value (CSSOM View, `caretPositionFromPoint`).
fn caret_at(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let (x, y) = (vm.to_number(arg(args, 0))? as f32, vm.to_number(arg(args, 1))? as f32);
    if !vm.doc_data(vm.document()).shown {
        return Ok(Value::NULL);
    }
    vm.tick(MODIFY_STEPS)?;
    let found = with_core(vm, |vm, core| {
        core.update_layout(vm);
        core.update_sticky(vm);
        if !(x >= 0.0 && y >= 0.0 && x <= core.viewport.width && y <= core.viewport.height) {
            return None;
        }
        let hit = core.hit_test(vm, x, y)?;
        let within = if vm.is_element(hit) { Some(hit) } else { vm.flat_parent_element(hit) };
        if let Some((units, steps)) = within.and_then(|n| core.caret_in_control(vm, n, x, y)) {
            return Some((within?, units, steps));
        }
        let fragment = core.current_fragment(vm)?;
        let map = Map::build(vm, fragment, core.scroll);
        let pos = map.position_at(vm, core.hosts.text.get_mut().as_mut(), x, y, within, false)?;
        Some((pos.node, to_units(vm, pos), map.lines.len() as u64 * MODIFY_LINE_STEPS))
    })
    .flatten();
    let Some((node, offset, steps)) = found else { return Ok(Value::NULL) };
    vm.tick(steps)?;
    Ok(Value::obj(vm.new_array(vec![node.value(), Value::num(offset as f64)])))
}

/// The steps of the task for one `Selection.modify`, and for each line of the document: the call makes the
/// places of the boundary points from the fragment tree.
const MODIFY_STEPS: u64 = 200;
const MODIFY_LINE_STEPS: u64 = 20;

/// `$.selText(document)`: the text of the selection as the user sees it.
fn sel_text(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    if doc != vm.document() {
        return Ok(vm.str(""));
    }
    with_core(vm, |vm, c| c.update_layout(vm));
    let Some((start, end, _)) = editing::range(vm) else { return Ok(vm.str("")) };
    let (text, steps) = editing::shown_text(vm, start, end);
    vm.tick(steps)?;
    Ok(vm.str(&text))
}

/// `$.selModify(document, alter, direction, granularity)`: moves the focus of the selection of the document
/// that the page shows. An argument that is not a keyword changes nothing.
fn sel_modify(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let (alter, direction, granularity) = (string(vm, arg(args, 1))?, string(vm, arg(args, 2))?, string(vm, arg(args, 3))?);
    let word = |text: &str, names: &[&str]| names.iter().position(|n| text.eq_ignore_ascii_case(n));
    let (Some(alter), Some(way), Some(grain)) = (
        word(&alter, &["move", "extend"]),
        word(&direction, &["forward", "backward", "left", "right"]),
        word(&granularity, &["character", "word", "line", "lineboundary", "paragraph", "paragraphboundary", "documentboundary"]),
    ) else {
        return Ok(Value::UNDEFINED);
    };
    let extend = alter == 1;
    let way = [Way::Forward, Way::Backward, Way::Left, Way::Right][way];
    let grain = [Grain::Character, Grain::Word, Grain::Line, Grain::LineBoundary, Grain::Paragraph, Grain::ParagraphBoundary, Grain::DocumentBoundary][grain];
    // A document of another frame has no layout here.
    if doc != vm.document() || !vm.doc_data(doc).shown {
        return Ok(Value::UNDEFINED);
    }
    let Some((anchor, focus)) = vm.selection_of(doc) else { return Ok(Value::UNDEFINED) };
    let Some(root) = editing::editing_host(vm, focus.node).or_else(|| vm.root_element()) else { return Ok(Value::UNDEFINED) };
    vm.tick(MODIFY_STEPS)?;
    if !extend && anchor != focus && grain == Grain::Character {
        // The caret goes to the end of the selection on the side of the move.
        let rtl = editing::element_of(vm, focus.node).and_then(|e| vm.style(e)).is_some_and(|s| s.direction == crate::style::Direction::Rtl);
        let forward = match way {
            Way::Forward => true,
            Way::Backward => false,
            Way::Left | Way::Right => (way == Way::Right) != rtl,
        };
        let anchor_first = editing::compare(vm, anchor, focus) == Ordering::Less;
        let to = if forward == anchor_first { focus } else { anchor };
        vm.set_selection_of(doc, Some((to, to)));
        return Ok(Value::UNDEFINED);
    }
    let found = with_core(vm, |vm, core| {
        core.update_layout(vm);
        core.update_sticky(vm);
        let fragment = core.current_fragment(vm)?;
        let map = Map::build(vm, fragment, core.scroll);
        let to = map.moved(vm, core.hosts.text.get_mut().as_mut(), focus, way, grain, root);
        Some((to, map.lines.len() as u64))
    })
    .flatten();
    let Some((to, lines)) = found else { return Ok(Value::UNDEFINED) };
    vm.tick(lines * MODIFY_LINE_STEPS)?;
    if let Some(to) = to {
        vm.set_selection_of(doc, Some(if extend { (anchor, to) } else { (to, to) }));
    }
    Ok(Value::UNDEFINED)
}

/// `$.selWatch(document)`: a script has the Range object of the selection. The page asks the bindings for the
/// state of that object before it reads the selection (`hooks.syncSelection`).
fn sel_watch(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    vm.doc_data_mut(doc).selection_watch = true;
    Ok(Value::UNDEFINED)
}

/// The result of a clipboard event: false if a listener canceled it, and the text and the HTML that the
/// listeners put into the event.
pub(crate) struct ClipboardResult {
    pub go: bool,
    pub text: String,
    pub html: String,
}

/// Dispatches a `copy`, `cut`, or `paste` event at a node. The event of a paste has the text and the HTML of
/// the clipboard; the listeners of the other events can put data into the event.
pub(crate) fn fire_clipboard(vm: &mut Vm, target: NodeId, kind: &str, text: &str, html: &str) -> JsResult<ClipboardResult> {
    let (k, t, h) = (vm.str(kind), vm.str(text), vm.str(html));
    let event = hook(vm, "makeClipboardEvent", &[k, t, h])?;
    let go = super::events::fire_made(vm, target.value(), event, true)?;
    let (plain, rich) = (vm.str("text/plain"), vm.str("text/html"));
    let text = hook(vm, "clipboardData", &[event, plain])?;
    let html = hook(vm, "clipboardData", &[event, rich])?;
    let (text, html) = (string(vm, text)?, string(vm, html)?);
    // A script that keeps the event reads no data after the dispatch.
    hook(vm, "closeClipboardEvent", &[event])?;
    Ok(ClipboardResult { go, text, html })
}

// ---- The clipboard for scripts ----

/// The largest number of bytes of one write of a script.
const MAX_CLIPBOARD_BYTES: usize = 16 * 1024 * 1024;
/// The largest number of calls of `write` of one document that wait for the values of their item.
const MAX_WAITING_WRITES: u32 = 8;

/// True if a script of the document of the current realm can use the clipboard now: the document is a secure
/// context of the origin of the page, and the user acted in it less than `ACTIVATION_MS` ago.
fn clipboard_allowed(vm: &mut Vm) -> bool {
    let allowed = crate::frames::secure_context(vm) && !crate::frames::foreign_document(vm);
    allowed && with_core(vm, |_, c| c.hosts.clock.now() - c.activated <= crate::page::ACTIVATION_MS).unwrap_or(false)
}

/// `$.secureContext()`: true if the document is a secure context. The bindings call it at their start.
fn secure_context(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    Ok(Value::bool(crate::dom::state(vm).secure))
}

/// `$.clipboardStart()`: a call of `write` starts. The values of its item can come after the activation of the
/// user ended, so Rust counts the calls that it permitted. False refuses the call.
fn clipboard_start(vm: &mut Vm, _: Value, _: &[Value]) -> R {
    let ok = clipboard_allowed(vm)
        && with_core(vm, |_, c| {
            let room = c.clipboard_writes < MAX_WAITING_WRITES;
            c.clipboard_writes += u32::from(room);
            room
        })
        .unwrap_or(false);
    Ok(Value::bool(ok))
}

/// `$.clipboardWrite(text, html, started)`: writes the clipboard. `text` and `html` are strings or `null`. With
/// `started`, the call uses one call of `$.clipboardStart`; with `null` for both, it only ends that call. False
/// refuses the write.
fn clipboard_write(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let mut data = [None, None];
    for (i, part) in data.iter_mut().enumerate() {
        if !arg(args, i).is_null() {
            *part = Some(string(vm, arg(args, i))?);
        }
    }
    let [text, html] = data;
    let allowed = if vm.to_boolean(arg(args, 2)) {
        with_core(vm, |_, c| {
            let started = c.clipboard_writes > 0;
            c.clipboard_writes = c.clipboard_writes.saturating_sub(1);
            started
        })
        .unwrap_or(false)
    } else {
        clipboard_allowed(vm)
    };
    let size = text.as_ref().map_or(0, String::len) + html.as_ref().map_or(0, String::len);
    if !allowed || size > MAX_CLIPBOARD_BYTES {
        return Ok(Value::bool(false));
    }
    if text.is_some() || html.is_some() {
        with_core(vm, |_, c| {
            // A write replaces the text and the HTML of the clipboard.
            c.clipboard.write_text(text.as_deref().unwrap_or(""));
            if let Some(html) = &html {
                c.clipboard.write_html(html);
            }
        });
    }
    Ok(Value::bool(true))
}

/// `$.clipboardRead(rich)`: the text and, with `rich`, the HTML of the clipboard: strings or `null`. The result is
/// `null` if the page or the host refuses the read.
fn clipboard_read(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let rich = vm.to_boolean(arg(args, 0));
    if !clipboard_allowed(vm) {
        return Ok(Value::NULL);
    }
    let data = with_core(vm, |_, c| {
        let url = c.url.clone();
        if c.clipboard.host.as_mut().is_some_and(|h| !h.allow_script_read(&url)) {
            return None;
        }
        Some((c.clipboard.read_text(), if rich { c.clipboard.read_html() } else { None }))
    });
    let Some((text, html)) = data.flatten() else { return Ok(Value::NULL) };
    let mut value = |part: Option<String>| part.map_or(Value::NULL, |t| vm.str(&t));
    let parts = vec![value(text), value(html)];
    Ok(Value::obj(vm.new_array(parts)))
}

// ---- The editing of an editing host ----

/// The size of the step of a deletion at a collapsed selection.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Char,
    Word,
    Line,
}

/// One edit of an editing host.
pub(crate) enum Edit {
    /// Text replaces the selection. A line feed starts a new line.
    Text(String),
    /// The nodes of the HTML replace the selection. `clean` is true for the data of a paste (`commands::sanitize`).
    /// `text` is the plain text of the same data, for the `dataTransfer` of the input events.
    Html { html: String, text: String, clean: bool },
    /// The selected content goes away. A collapsed selection removes one unit before or after it.
    Delete { forward: bool, unit: Unit },
    /// The block of the selection splits (the Enter key).
    Paragraph,
    LineBreak,
    /// The selected text gets the format, or loses it if all of it has the format.
    Format(Format),
    History { redo: bool },
    /// Text replaces a range: the committed text replaces the text of a composition of the input method.
    Replace { range: (Pos, Pos), text: String },
    /// The text of a composition replaces the text of the composition before it (`range`), or the selection.
    /// The text goes into the document as it is, so that the page finds it again.
    Composition { range: Option<(Pos, Pos)>, text: String },
    /// A command of a script that changes the format or the blocks of the selection. `data` is the `data` of
    /// its `input` event.
    Command { command: Command, data: Option<String> },
    /// The text that the user accepted in a composition replaces the text of the composition (`range`), or the
    /// selection. `update` is true if a `compositionupdate` event comes before the change.
    Commit { range: Option<(Pos, Pos)>, text: String, update: bool },
}

/// The place of an edit: the editing host, and the range that the edit changes.
struct Target {
    /// The document of the editing host. It can be the document of another frame of the same origin.
    doc: NodeId,
    host: NodeId,
    start: Pos,
    end: Pos,
}

/// The boundary point one unit from `pos` in the editing host. The function makes the layout current.
/// A document of another frame has no layout here: a script that edits it removes one character of a text node.
fn unit_from(vm: &mut Vm, doc: NodeId, host: NodeId, pos: Pos, forward: bool, unit: Unit) -> Option<Pos> {
    if doc != vm.document() {
        let text = vm.text(pos.node)?;
        let at = crate::input::edit::floor_boundary(text, pos.offset.min(text.len()));
        let to = if forward { crate::input::edit::next_boundary(text, at) } else { crate::input::edit::prev_boundary(text, at) };
        return (to != at).then_some(Pos::new(pos.node, to));
    }
    with_core(vm, |vm, core| {
        core.update_layout(vm);
        core.update_sticky(vm);
        let root = core.current_fragment(vm)?;
        let map = Map::build(vm, root, core.scroll);
        let text = core.hosts.text.get_mut().as_mut();
        match unit {
            Unit::Char => map.step(vm, text, pos, forward, host),
            Unit::Word => map.word(vm, text, pos, forward, host),
            Unit::Line => map.line_edge(vm, text, pos, forward, host),
        }
    })
    .flatten()
}

/// The range of the selection in one editing host. `None` if the document has no selection, or if the user
/// cannot edit at one of its ends.
fn selection_target(vm: &Vm, doc: NodeId) -> Option<Target> {
    if !vm.doc_data(doc).shown {
        return None;
    }
    let (anchor, focus) = vm.selection_of(doc)?;
    let (start, end) = if editing::compare(vm, anchor, focus) == Ordering::Greater { (focus, anchor) } else { (anchor, focus) };
    let host = editing::editing_host(vm, start.node)?;
    (editing::editing_host(vm, end.node) == Some(host)).then_some(Target { doc, host, start, end })
}

fn target(vm: &mut Vm, doc: NodeId, edit: &Edit) -> Option<Target> {
    let mut t = selection_target(vm, doc)?;
    match edit {
        Edit::Delete { forward, unit } if t.start == t.end => {
            // No content in that direction: the range stays collapsed, and the edit changes nothing.
            if let Some(to) = unit_from(vm, doc, t.host, t.start, *forward, *unit) {
                if editing::editing_host(vm, to.node) == Some(t.host) {
                    match editing::compare(vm, to, t.start) {
                        Ordering::Less => t.start = to,
                        _ => t.end = to,
                    }
                }
            }
        }
        Edit::Replace { range, .. } | Edit::Composition { range: Some(range), .. } | Edit::Commit { range: Some(range), .. } => {
            let ok = [range.0, range.1].iter().all(|p| vm.is_connected(p.node) && editing::editing_host(vm, p.node) == Some(t.host) && p.offset <= vm.node_length(p.node));
            if !ok || editing::compare(vm, range.0, range.1) == Ordering::Greater {
                return None;
            }
            (t.start, t.end) = *range;
        }
        _ => {}
    }
    Some(t)
}

/// Dispatches a `beforeinput` or an `input` event of an edit at the editing host.
/// `content` has the `data` of the event, and the plain text and the HTML of its `dataTransfer`.
fn fire_input(vm: &mut Vm, t: &Target, kind: &str, input_type: &str, content: (Option<&str>, Option<(&str, &str)>), cancelable: bool, user: bool) -> JsResult<bool> {
    let (data, transfer) = content;
    let (k, i) = (vm.str(kind), vm.str(input_type));
    let d = match data {
        Some(d) => vm.str(d),
        None => Value::NULL,
    };
    // Only a `beforeinput` event has target ranges (Input Events, section 5.1.2).
    let range = if kind != "beforeinput" || input_type.starts_with("history") {
        Value::NULL
    } else {
        let values = vec![t.start.node.value(), Value::num(to_units(vm, t.start) as f64), t.end.node.value(), Value::num(to_units(vm, t.end) as f64)];
        Value::obj(vm.new_array(values))
    };
    let composing = Value::bool(input_type.ends_with("CompositionText"));
    let (text, html) = match transfer {
        Some((text, html)) => (vm.str(text), vm.str(html)),
        None => (Value::NULL, Value::NULL),
    };
    let event = hook(vm, "makeInputEvent", &[k, i, d, Value::bool(cancelable), composing, range, text, html])?;
    super::events::fire_made(vm, t.host.value(), event, user)
}

/// True if white space does not collapse at a boundary point.
fn keeps_spaces(vm: &Vm, pos: Pos) -> bool {
    editing::element_of(vm, pos.node).and_then(|e| vm.style(e)).is_some_and(|s| s.keeps_spaces())
}

/// The characters before and after a boundary point in its line. `None` at the start and at the end of a line.
fn around(vm: &Vm, pos: Pos) -> (Option<char>, Option<char>) {
    // The character at the edge of a sibling node. An inline element counts as a letter.
    let of = |n: Option<NodeId>, last: bool| -> Option<char> {
        let n = n?;
        match vm.text(n) {
            Some(text) => if last { text.chars().next_back() } else { text.chars().next() },
            None => (vm.is_element(n) && !vm.is_html(n, "br") && !editing::is_block(vm, n)).then_some('x'),
        }
    };
    match vm.text(pos.node) {
        Some(text) => {
            let at = crate::input::edit::floor_boundary(text, pos.offset.min(text.len()));
            let before = text[..at].chars().next_back().or_else(|| of(vm.prev_sibling(pos.node), true));
            let after = text[at..].chars().next().or_else(|| of(vm.next_sibling(pos.node), false));
            (before, after)
        }
        None => (of(pos.offset.checked_sub(1).and_then(|i| vm.child_at(pos.node, i)), true), of(vm.child_at(pos.node, pos.offset), false)),
    }
}

/// Inserts the text of the user at a boundary point. A space that would not show becomes a no-break space, and
/// a no-break space before the place becomes a space again when text comes after it.
fn insert_typed(vm: &mut Vm, pos: Pos, text: &str) -> JsResult<Pos> {
    Ok(insert_typed_len(vm, pos, text)?.0)
}

/// The same, with the number of bytes that the text has in the document.
fn insert_typed_len(vm: &mut Vm, mut pos: Pos, text: &str) -> JsResult<(Pos, usize)> {
    if keeps_spaces(vm, pos) {
        return Ok((commands::insert_text(vm, pos, text)?, text.len()));
    }
    let (before, after) = around(vm, pos);
    if let (Some(old), Some('\u{a0}')) = (vm.text(pos.node).map(str::to_string), before) {
        let at = crate::input::edit::floor_boundary(&old, pos.offset.min(old.len()));
        if at >= 2 && old[..at].ends_with('\u{a0}') {
            let head = &old[..at - 2];
            if head.chars().next_back().is_some_and(|c| !matches!(c, ' ' | '\u{a0}' | '\t' | '\n')) {
                super::node::set_data(vm, pos.node, &format!("{head} {}", &old[at..]))?;
                pos = Pos::new(pos.node, at - 1);
                let shown = commands::visible_spaces(text, Some(' '), after);
                return Ok((commands::insert_text(vm, pos, &shown)?, shown.len()));
            }
        }
    }
    let shown = commands::visible_spaces(text, before, after);
    Ok((commands::insert_text(vm, pos, &shown)?, shown.len()))
}

/// Inserts text with lines. A line feed is a line break (or a line feed where white space does not collapse).
fn insert_lines(vm: &mut Vm, host: NodeId, mut pos: Pos, text: &str) -> JsResult<Pos> {
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            vm.tick(64)?;
            pos = if keeps_spaces(vm, pos) { commands::insert_text(vm, pos, "\n")? } else { commands::insert_line_break(vm, host, pos)? };
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.is_empty() {
            pos = insert_typed(vm, pos, line)?;
        }
    }
    Ok(pos)
}

/// The formats that the next text gets, if the selection did not change since the user asked for them.
fn pending(vm: &mut Vm, doc: NodeId) -> Vec<(Format, bool)> {
    let d = vm.doc_data_mut(doc);
    if d.edits.pending_epoch != d.selection_epoch {
        d.edits.pending.clear();
    }
    d.edits.pending.clone()
}

/// Changes the tree for an edit. Returns the new selection, or `None` if the edit changed nothing.
fn apply(vm: &mut Vm, t: &Target, edit: &Edit) -> JsResult<Option<(Pos, Pos)>> {
    let host = t.host;
    let collapsed = t.start == t.end;
    let caret = |p: Pos| Some((p, p));
    Ok(match edit {
        Edit::Text(text) | Edit::Replace { text, .. } | Edit::Commit { text, .. } => {
            if collapsed && text.is_empty() {
                return Ok(None);
            }
            let formats = pending(vm, t.doc);
            let pos = commands::delete_range(vm, host, t.start, t.end)?;
            if formats.is_empty() || text.contains('\n') || text.is_empty() {
                return Ok(caret(insert_lines(vm, host, pos, text)?));
            }
            // The formats that the user set at the caret go to the text: it is in one text node.
            let (end, len) = insert_typed_len(vm, pos, text)?;
            let mut range = (end, end);
            if vm.text(end.node).is_some() && end.offset >= len {
                for (format, on) in formats {
                    let (from, to) = (range.1.offset.saturating_sub(len), range.1.offset);
                    let (start, end) = (Pos::new(range.1.node, from), Pos::new(range.1.node, to));
                    if commands::format_state(vm, host, start, end, format) != on {
                        range = commands::set_format(vm, host, start, end, format, on)?;
                    }
                }
            }
            caret(range.1)
        }
        Edit::Composition { text, .. } => {
            if collapsed && text.is_empty() {
                return Ok(None);
            }
            let pos = commands::delete_range(vm, host, t.start, t.end)?;
            caret(commands::insert_text(vm, pos, text)?)
        }
        Edit::Html { html, clean, .. } => {
            let pos = commands::delete_range(vm, host, t.start, t.end)?;
            let notes = crate::media::note_count(vm, host);
            let fragment = super::node::parse_fragment_for(vm, host, html)?;
            if *clean {
                commands::sanitize(vm, fragment);
                crate::media::forget_removed(vm, notes, fragment);
            }
            if editing::plaintext_only(vm, host) {
                let text = vm.text_content(fragment);
                caret(insert_lines(vm, host, pos, &text)?)
            } else {
                caret(commands::insert_fragment(vm, host, pos, fragment)?)
            }
        }
        Edit::Delete { .. } => {
            if collapsed {
                return Ok(None);
            }
            caret(commands::delete_range(vm, host, t.start, t.end)?)
        }
        Edit::Paragraph | Edit::LineBreak => {
            let pos = commands::delete_range(vm, host, t.start, t.end)?;
            if matches!(edit, Edit::LineBreak) || editing::plaintext_only(vm, host) {
                caret(if keeps_spaces(vm, pos) { commands::insert_text(vm, pos, "\n")? } else { commands::insert_line_break(vm, host, pos)? })
            } else {
                caret(commands::insert_paragraph(vm, host, pos)?)
            }
        }
        Edit::Format(format) => {
            if editing::plaintext_only(vm, host) {
                return Ok(None);
            }
            let on = !format_now(vm, t, *format);
            // Text is not below and above the line at the same time.
            let other = match format {
                Format::Subscript => Some(Format::Superscript),
                Format::Superscript => Some(Format::Subscript),
                _ => None,
            };
            if let Some(other) = other.filter(|_| on && !collapsed) {
                let (start, end) = commands::set_format(vm, host, t.start, t.end, other, false)?;
                return Ok(Some(commands::set_format(vm, host, start, end, *format, true)?));
            }
            if collapsed {
                // The next text gets the format.
                let d = vm.doc_data_mut(t.doc);
                d.edits.pending.retain(|(f, _)| f != format);
                d.edits.pending.push((*format, on));
                d.edits.pending_epoch = d.selection_epoch;
                // The text with the new format is a new entry of the history.
                d.edits.end_group();
                return Ok(None);
            }
            Some(commands::set_format(vm, host, t.start, t.end, *format, on)?)
        }
        Edit::Command { command, .. } => {
            if editing::plaintext_only(vm, host) {
                return Ok(None);
            }
            format::run(vm, host, t.start, t.end, command)?
        }
        Edit::History { redo } => {
            if !commands::history_step(vm, host, *redo)? {
                return Ok(None);
            }
            vm.selection_of(t.doc)
        }
    })
}

/// The state of a format at the selection: the format that the next text gets.
fn format_now(vm: &mut Vm, t: &Target, format: Format) -> bool {
    if t.start == t.end {
        if let Some((_, on)) = pending(vm, t.doc).into_iter().find(|(f, _)| *f == format) {
            return on;
        }
    }
    commands::format_state(vm, t.host, t.start, t.end, format)
}

/// Does one edit in the editing host of the selection: the `beforeinput` event (if `before`), the change of the
/// tree, and the `input` event. No script runs while the tree changes. `user` is true if the user did the
/// edit: then the function is the start of a task. Returns false if the selection of the document is not in an
/// editing host.
pub(crate) fn edit(vm: &mut Vm, doc: NodeId, edit: Edit, input_type: &'static str, before: bool, user: bool) -> JsResult<bool> {
    let Some(mut t) = target(vm, doc, &edit) else { return Ok(false) };
    let data = match &edit {
        Edit::Text(text) | Edit::Replace { text, .. } | Edit::Composition { text, .. } | Edit::Commit { text, .. } => Some(text.clone()),
        Edit::Command { data, .. } => data.clone(),
        _ => None,
    };
    // The events of a paste, of a drop, and of a replacement have the content in `dataTransfer`, and `data` is null
    // (Input Events, section 5.1.3).
    let transfer = match &edit {
        _ if !matches!(input_type, "insertFromPaste" | "insertFromDrop" | "insertReplacementText") => None,
        Edit::Text(text) => Some((text.clone(), String::new())),
        Edit::Html { html, text, .. } => Some((text.clone(), html.clone())),
        _ => None,
    };
    let data = if transfer.is_some() { None } else { data };
    let parts = transfer.as_ref().map(|(text, html)| (text.as_str(), html.as_str()));
    // The `compositionupdate` event is between the `beforeinput` event and the change (UI Events, section 3.8.5).
    let update = matches!(edit, Edit::Composition { .. } | Edit::Commit { update: true, .. });
    if before {
        // A listener cannot cancel the text of a composition (Input Events, section 5.1.1).
        let cancelable = input_type != "insertCompositionText" && input_type != "deleteCompositionText";
        if !fire_input(vm, &t, "beforeinput", input_type, (data.as_deref(), parts), cancelable, user)? {
            return Ok(true);
        }
        // The listeners can change the tree and the selection.
        t = match target(vm, doc, &edit) {
            Some(t) => t,
            None => return Ok(true),
        };
        if update {
            let init = super::events::event_init(vm);
            let text = vm.str(data.as_deref().unwrap_or(""));
            vm.data(init, "data", text, WEC);
            vm.data(init, "bubbles", Value::TRUE, WEC);
            super::events::fire_with(vm, t.host.value(), "CompositionEvent", "compositionupdate", init, false)?;
            t = match target(vm, doc, &edit) {
                Some(t) => t,
                None => return Ok(true),
            };
        }
    }
    let history = matches!(edit, Edit::History { .. });
    let snapshot = if history { None } else { Snapshot::take(vm, t.host) };
    let Some(selection) = apply(vm, &t, &edit)? else { return Ok(true) };
    vm.set_selection_of(doc, Some(selection));
    if !history {
        let mut edits = std::mem::take(&mut vm.doc_data_mut(doc).edits);
        edits.record(vm, t.host, snapshot, input_type);
        vm.doc_data_mut(doc).edits = edits;
    }
    if vm.is_connected(t.host) {
        fire_input(vm, &t, "input", input_type, (data.as_deref(), parts), false, user)?;
    }
    Ok(true)
}

/// True if the editing host of the selection has an edit to take back, or to do again.
pub(crate) fn can_step(vm: &Vm, doc: NodeId, redo: bool) -> bool {
    selection_target(vm, doc).is_some_and(|t| vm.doc_data(doc).edits.can_step(vm, t.host, redo))
}

// ---- The editing commands of a script ----

/// The commands of `document.execCommand`. A name that is not in the list is not supported.
const COMMANDS: [&str; 37] = [
    "backcolor", "bold", "createlink", "defaultparagraphseparator", "delete", "fontname", "fontsize", "forecolor", "formatblock", "forwarddelete", "hilitecolor", "indent", "inserthorizontalrule",
    "inserthtml", "insertimage", "insertlinebreak", "insertorderedlist", "insertparagraph", "inserttext", "insertunorderedlist", "italic", "justifycenter", "justifyfull", "justifyleft", "justifyright",
    "outdent", "redo", "removeformat", "selectall", "strikethrough", "stylewithcss", "subscript", "superscript", "underline", "undo", "unlink", "usecss",
];

fn command_arg(vm: &mut Vm, v: Value) -> JsResult<Option<&'static str>> {
    let name = string(vm, v)?.to_ascii_lowercase();
    Ok(COMMANDS.iter().find(|c| **c == name).copied())
}

/// The command of a name that changes the format or the blocks of the selection, and the `inputType` and the
/// `data` of its `input` event. `None` if the name is not such a command, or if the value is not correct.
fn format_command(name: &str, value: &str) -> Option<(Command, &'static str, Option<String>)> {
    let value = value.trim_ascii();
    // A color is a color of CSS. A value without the number sign of a hexadecimal color gets one.
    let color = || {
        let ok = |text: &str| super::canvas::css_color(text).is_some();
        if ok(value) {
            Some(value.to_string())
        } else {
            Some(format!("#{value}")).filter(|v| ok(v))
        }
    };
    Some(match name {
        "forecolor" => {
            let c = color()?;
            (Command::Value(Valued::ForeColor, c.clone()), "formatFontColor", Some(c))
        }
        "backcolor" | "hilitecolor" => {
            let c = color()?;
            (Command::Value(Valued::BackColor, c.clone()), "formatBackColor", Some(c))
        }
        "fontname" if !value.is_empty() => (Command::Value(Valued::FontName, value.to_string()), "formatFontName", Some(value.to_string())),
        "fontsize" => {
            // A number from 1 to 7. A sign makes the number relative to the size 3.
            let relative = value.starts_with('+') || value.starts_with('-');
            let n: i32 = value.trim_start_matches('+').parse().ok()?;
            let size = (if relative { 3 + n } else { n }).clamp(1, 7);
            (Command::Value(Valued::FontSize, size.to_string()), "", None)
        }
        "createlink" if !value.is_empty() => (Command::Link(value.to_string()), "insertLink", Some(value.to_string())),
        "unlink" => (Command::Unlink, "", None),
        "removeformat" => (Command::RemoveFormat, "formatRemove", None),
        "formatblock" => {
            let wanted = value.trim_start_matches('<').trim_end_matches('>').to_ascii_lowercase();
            (Command::Block(format::BLOCK_NAMES.iter().find(|n| **n == wanted).copied()?), "", None)
        }
        "insertorderedlist" => (Command::List { ordered: true }, "insertOrderedList", None),
        "insertunorderedlist" => (Command::List { ordered: false }, "insertUnorderedList", None),
        "indent" => (Command::Indent, "formatIndent", None),
        "outdent" => (Command::Outdent, "formatOutdent", None),
        "justifyleft" => (Command::Justify("left"), "formatJustifyLeft", None),
        "justifycenter" => (Command::Justify("center"), "formatJustifyCenter", None),
        "justifyright" => (Command::Justify("right"), "formatJustifyRight", None),
        "justifyfull" => (Command::Justify("justify"), "formatJustifyFull", None),
        "inserthorizontalrule" => (Command::Rule, "insertHorizontalRule", None),
        "insertimage" if !value.is_empty() => (Command::Image(value.to_string()), "", None),
        _ => return None,
    })
}

/// `$.execCommand(document, name, value)`. A command gives no `beforeinput` event (as in other browsers).
fn exec_command(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let Some(name) = command_arg(vm, arg(args, 1))? else { return Ok(Value::FALSE) };
    let value = string(vm, arg(args, 2))?;
    let done = match name {
        "inserttext" => edit(vm, doc, Edit::Text(value), "insertText", false, false)?,
        "inserthtml" => edit(vm, doc, Edit::Html { html: value, text: String::new(), clean: false }, "insertHTML", false, false)?,
        "delete" => edit(vm, doc, Edit::Delete { forward: false, unit: Unit::Char }, "deleteContentBackward", false, false)?,
        "forwarddelete" => edit(vm, doc, Edit::Delete { forward: true, unit: Unit::Char }, "deleteContentForward", false, false)?,
        "insertparagraph" => edit(vm, doc, Edit::Paragraph, "insertParagraph", false, false)?,
        "insertlinebreak" => edit(vm, doc, Edit::LineBreak, "insertLineBreak", false, false)?,
        "bold" | "italic" | "underline" | "strikethrough" | "subscript" | "superscript" => match Format::from_command(name) {
            // A host for plain text takes no format.
            Some(_) if selection_target(vm, doc).is_some_and(|t| editing::plaintext_only(vm, t.host)) => false,
            Some(f) => edit(vm, doc, Edit::Format(f), f.input_type(), false, false)?,
            None => false,
        },
        "undo" => can_step(vm, doc, false) && edit(vm, doc, Edit::History { redo: false }, "historyUndo", false, false)?,
        "redo" => can_step(vm, doc, true) && edit(vm, doc, Edit::History { redo: true }, "historyRedo", false, false)?,
        // The two commands set a state of the document. `useCSS` is the old name with the opposite value.
        "stylewithcss" | "usecss" => {
            let on = !value.trim_ascii().eq_ignore_ascii_case("false");
            vm.doc_data_mut(doc).edits.style_with_css = on == (name == "stylewithcss");
            true
        }
        "defaultparagraphseparator" => {
            let value = value.trim_ascii().to_ascii_lowercase();
            let ok = value == "p" || value == "div";
            if ok {
                vm.doc_data_mut(doc).edits.paragraphs = value == "p";
            }
            ok
        }
        "selectall" => {
            // All of the editing host of the selection, or all of the body.
            let root = selection_target(vm, doc).map(|t| t.host).or_else(|| {
                let root = vm.children(doc).find(|c| vm.is_element(*c))?;
                vm.children(root).find(|c| vm.is_html(*c, "body")).or(Some(root))
            });
            match root.filter(|_| vm.doc_data(doc).shown) {
                Some(root) => {
                    let end = Pos::new(root, vm.node_length(root));
                    vm.set_selection_of(doc, Some((Pos::new(root, 0), end)));
                    true
                }
                None => false,
            }
        }
        _ => match format_command(name, &value) {
            // A host for plain text takes no format.
            Some(_) if selection_target(vm, doc).is_some_and(|t| editing::plaintext_only(vm, t.host)) => false,
            Some((command, input_type, data)) => {
                // The layout gives the blocks of the selection.
                if doc == vm.document() {
                    with_core(vm, |vm, core| core.update_layout(vm));
                }
                edit(vm, doc, Edit::Command { command, data }, input_type, false, false)?
            }
            None => false,
        },
    };
    Ok(Value::bool(done))
}

/// `$.commandSupported(name)`.
fn command_supported(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    Ok(Value::bool(command_arg(vm, arg(args, 0))?.is_some()))
}

/// `$.commandEnabled(document, name)`: true if the command can do its work now.
fn command_enabled(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let Some(name) = command_arg(vm, arg(args, 1))? else { return Ok(Value::FALSE) };
    Ok(Value::bool(match name {
        "selectall" => vm.doc_data(doc).shown,
        "stylewithcss" | "usecss" | "defaultparagraphseparator" => true,
        "undo" => can_step(vm, doc, false),
        "redo" => can_step(vm, doc, true),
        "inserttext" | "inserthtml" | "delete" | "forwarddelete" | "insertparagraph" | "insertlinebreak" => selection_target(vm, doc).is_some(),
        // A host for plain text takes no format.
        _ => selection_target(vm, doc).is_some_and(|t| !editing::plaintext_only(vm, t.host)),
    }))
}

/// The node that gives a command its state and its value: the first text of the selection, or the node at its
/// start.
fn first_node(vm: &Vm, t: &Target) -> NodeId {
    commands::first_text(vm, t.start, t.end).or_else(|| vm.child_at(t.start.node, t.start.offset)).unwrap_or(t.start.node)
}

/// The state of a command at the selection. `None` for a command without a state.
fn state_of(vm: &mut Vm, doc: NodeId, name: &str) -> Option<bool> {
    if name == "stylewithcss" || name == "usecss" {
        return Some(vm.doc_data(doc).edits.style_with_css == (name == "stylewithcss"));
    }
    let block = match name {
        "insertorderedlist" => Some(Command::List { ordered: true }),
        "insertunorderedlist" => Some(Command::List { ordered: false }),
        "justifyleft" => Some(Command::Justify("left")),
        "justifycenter" => Some(Command::Justify("center")),
        "justifyright" => Some(Command::Justify("right")),
        "justifyfull" => Some(Command::Justify("justify")),
        _ => None,
    };
    let format = Format::from_command(name);
    if block.is_none() && format.is_none() {
        return None;
    }
    let Some(t) = selection_target(vm, doc) else { return Some(false) };
    Some(match (format, block) {
        (Some(format), _) => format_now(vm, &t, format),
        (None, Some(command)) => {
            if doc == vm.document() {
                with_core(vm, |vm, core| core.update_layout(vm));
            }
            let at = first_node(vm, &t);
            format::block_state(vm, t.host, at, &command)
        }
        (None, None) => false,
    })
}

/// `$.commandState(document, name)`: true if the selected content has the format of the command.
fn command_state(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let Some(name) = command_arg(vm, arg(args, 1))? else { return Ok(Value::FALSE) };
    Ok(Value::bool(state_of(vm, doc, name).unwrap_or(false)))
}

/// `$.commandValue(document, name)`: the value of the command at the start of the selection, as text. A
/// command with a state gives `true` or `false`, as other browsers do.
fn command_value(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    let Some(name) = command_arg(vm, arg(args, 1))? else { return Ok(vm.str("")) };
    if name == "defaultparagraphseparator" {
        return Ok(vm.str(if vm.doc_data(doc).edits.paragraphs { "p" } else { "div" }));
    }
    if let Some(state) = state_of(vm, doc, name) {
        return Ok(vm.str(if state { "true" } else { "false" }));
    }
    let valued = match name {
        "forecolor" => Some(Valued::ForeColor),
        "backcolor" | "hilitecolor" => Some(Valued::BackColor),
        "fontname" => Some(Valued::FontName),
        "fontsize" => Some(Valued::FontSize),
        _ => None,
    };
    let Some(t) = selection_target(vm, doc).filter(|_| valued.is_some() || name == "formatblock") else { return Ok(vm.str("")) };
    if doc == vm.document() {
        with_core(vm, |vm, core| core.update_layout(vm));
    }
    let at = first_node(vm, &t);
    let text = match valued {
        Some(what) => format::value_of(vm, at, what),
        None => format::block_name(vm, t.host, at).to_string(),
    };
    Ok(vm.str(&text))
}

/// `$.editable(node)`: 0 if the attributes do not make the node editable, 2 for an editing host, 1 for the other nodes.
fn editable(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let n = super::node_arg(vm, arg(args, 0))?;
    let host = editing::editing_host(vm, n) == Some(n);
    Ok(Value::num(if !editing::is_attr_editable(vm, n) { 0.0 } else if host { 2.0 } else { 1.0 }))
}

/// `$.designMode(document)` and `$.designMode(document, on)`: the state of `document.designMode`.
fn design_mode(vm: &mut Vm, _: Value, args: &[Value]) -> R {
    let doc = doc_arg(vm, arg(args, 0))?;
    if args.len() > 1 {
        let on = vm.to_boolean(arg(args, 1));
        if vm.doc_data(doc).design_mode != on {
            vm.doc_data_mut(doc).design_mode = on;
            // The caret and the selection paint again.
            vm.doc_data_mut(doc).selection_epoch += 1;
        }
    }
    Ok(Value::bool(vm.doc_data(doc).design_mode))
}

pub(crate) fn install_internal(vm: &mut Vm, internal: ObjId) {
    let list: &[(&str, u32, gloria_js::NativeFn)] = &[
        ("selEpoch", 1, sel_epoch),
        ("selGet", 1, sel_get),
        ("selSet", 5, sel_set),
        ("selWatch", 1, sel_watch),
        ("selModify", 4, sel_modify),
        ("selText", 1, sel_text),
        ("caretAt", 2, caret_at),
        ("execCommand", 3, exec_command),
        ("commandSupported", 1, command_supported),
        ("commandEnabled", 2, command_enabled),
        ("commandState", 2, command_state),
        ("commandValue", 2, command_value),
        ("editable", 1, editable),
        ("designMode", 2, design_mode),
        ("secureContext", 0, secure_context),
        ("clipboardStart", 0, clipboard_start),
        ("clipboardWrite", 3, clipboard_write),
        ("clipboardRead", 1, clipboard_read),
    ];
    for (name, length, func) in list {
        vm.method(internal, name, *length, *func);
    }
}
