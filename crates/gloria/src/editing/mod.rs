//! The selection of a document, and the editing of a document by the user (`contenteditable`).
//!
//! - This file: the boundary points of the selection, their order, the text and the HTML of the selection, and
//!   the editing hosts. It has no layout.
//! - [`geom`]: the places of the boundary points on the screen: from a point to a boundary point, from a
//!   boundary point to the rectangle of the caret, and the moves of the caret.
//! - [`commands`]: the changes of the tree that typing, deleting, and the editing commands make.
//!
//! The selection of a document is in its `DocumentData` (`DomTree::selection_of`). `window.getSelection()`
//! reads and writes the same state (`js/editing.rs`).

pub(crate) mod commands;
pub(crate) mod format;
pub(crate) mod geom;

use crate::dom::{Dom, DomTree, NodeId, NodeKind, Pos};
use crate::layout::tree::transformed_part;
use crate::style::{Display, TextTransform, UserModify, UserSelect, Visibility};
use std::cmp::Ordering;

/// The nodes from the root to `n`. A shadow root is below its host.
fn path(dom: &Dom, n: NodeId) -> Vec<NodeId> {
    let mut out = vec![n];
    let mut cur = dom.composed_parent(n);
    while let Some(p) = cur {
        out.push(p);
        cur = dom.composed_parent(p);
    }
    out.reverse();
    out
}

/// The number of a child for the order of the tree. A shadow root is before the children of its host.
fn order_index(dom: &Dom, n: NodeId) -> isize {
    if dom.parent(n).is_none() {
        -1
    } else {
        dom.index_of(n) as isize
    }
}

/// The number of nodes that `compare` visits at most for one of its points.
pub(crate) fn compare_work(dom: &Dom, n: NodeId) -> usize {
    let mut work = 1;
    let mut at = Some(n);
    while let Some(c) = at {
        work += 1 + dom.index_of(c);
        at = dom.parent(c);
    }
    work
}

/// The order of two boundary points of one document in tree order.
pub(crate) fn compare(dom: &Dom, a: Pos, b: Pos) -> Ordering {
    if a.node == b.node {
        return a.offset.cmp(&b.offset);
    }
    let (pa, pb) = (path(dom, a.node), path(dom, b.node));
    let common = pa.iter().zip(&pb).take_while(|(x, y)| x == y).count();
    if common == pa.len() {
        // `a.node` contains `b.node`: the point is before the child with `b` or after it.
        return if order_index(dom, pb[common]) < a.offset as isize { Ordering::Greater } else { Ordering::Less };
    }
    if common == pb.len() {
        return if order_index(dom, pa[common]) < b.offset as isize { Ordering::Less } else { Ordering::Greater };
    }
    order_index(dom, pa[common]).cmp(&order_index(dom, pb[common]))
}

/// The selection of the document as a range: the start, the end, and true if the focus is the start.
pub(crate) fn range(dom: &Dom) -> Option<(Pos, Pos, bool)> {
    let (anchor, focus) = dom.doc_selection()?;
    Some(if compare(dom, focus, anchor) == Ordering::Less { (focus, anchor, true) } else { (anchor, focus, false) })
}

/// The boundary point before a node, and the one after it.
pub(crate) fn before(dom: &Dom, n: NodeId) -> Option<Pos> {
    Some(Pos::new(dom.parent(n)?, dom.index_of(n)))
}

pub(crate) fn after(dom: &Dom, n: NodeId) -> Option<Pos> {
    Some(Pos::new(dom.parent(n)?, dom.index_of(n) + 1))
}

/// The element of a boundary point: its node, or the parent of its node.
pub(crate) fn element_of(dom: &Dom, n: NodeId) -> Option<NodeId> {
    if dom.is_element(n) {
        Some(n)
    } else {
        dom.flat_parent_element(n)
    }
}

/// True for an element whose box is not an inline box: its start and its end are line breaks in the text of the
/// selection.
pub(crate) fn is_block(dom: &Dom, n: NodeId) -> bool {
    dom.is_element(n)
        && dom.style(n).is_some_and(|s| {
            !s.display.is_inline_box() && !matches!(s.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable | Display::TableCell | Display::Contents | Display::None)
        })
}

/// True for an element without a box.
fn is_hidden(dom: &Dom, n: NodeId) -> bool {
    dom.is_element(n) && dom.style(n).is_none_or(|s| s.display == Display::None)
}

/// True for an element that the selection has as one piece: a replaced element, a form control, and an element
/// that the user cannot edit in an editing host.
pub(crate) fn is_atom(dom: &Dom, n: NodeId) -> bool {
    let Some(e) = dom.element(n) else { return false };
    if e.name.ns == html5ever::ns!(svg) && &*e.name.local == "svg" {
        return true;
    }
    if ["img", "canvas", "iframe", "input", "textarea", "select", "button", "hr", "object", "embed", "video", "audio", "meter", "progress"].iter().any(|name| e.is_html(name)) {
        return true;
    }
    // An island that is not editable in an editing host.
    editable_attr(dom, n) == Some(Editable::False) && dom.flat_parent_element(n).is_some_and(|p| is_editable(dom, p))
}

/// The used value of `user-select` for an element (CSS Basic User Interface 4, section 6.1): `auto` takes the
/// value of the parent, and an editable element has `contain`.
pub(crate) fn user_select(dom: &Dom, n: NodeId) -> UserSelect {
    let mut cur = element_of(dom, n);
    while let Some(e) = cur {
        match dom.style(e).map(|s| s.user_select) {
            Some(UserSelect::Auto) | None => {}
            Some(v) => return v,
        }
        if editing_host(dom, e) == Some(e) {
            return UserSelect::Contain;
        }
        cur = dom.flat_parent_element(e);
    }
    UserSelect::Text
}

/// The nearest element, from `n` up, that has the used value `value` of its own.
pub(crate) fn user_select_root(dom: &Dom, n: NodeId, value: UserSelect) -> Option<NodeId> {
    let mut cur = element_of(dom, n);
    while let Some(e) = cur {
        match dom.style(e).map(|s| s.user_select) {
            Some(v) if v == value => return Some(e),
            Some(UserSelect::Auto) | None => {
                if value == UserSelect::Contain && editing_host(dom, e) == Some(e) {
                    return Some(e);
                }
            }
            Some(_) => return None,
        }
        cur = dom.flat_parent_element(e);
    }
    None
}

// ---- Editing hosts ----

/// The state of the `contenteditable` attribute of one element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Editable {
    True,
    PlaintextOnly,
    False,
}

/// The state of the `contenteditable` attribute of an element. `None` is the inherit state.
pub(crate) fn editable_attr(dom: &Dom, n: NodeId) -> Option<Editable> {
    let e = dom.element(n)?;
    if e.name.ns != html5ever::ns!(html) {
        return None;
    }
    let v = e.attr("contenteditable")?;
    if v.is_empty() || v.eq_ignore_ascii_case("true") {
        Some(Editable::True)
    } else if v.eq_ignore_ascii_case("plaintext-only") {
        Some(Editable::PlaintextOnly)
    } else if v.eq_ignore_ascii_case("false") {
        Some(Editable::False)
    } else {
        None
    }
}

/// The state of a node. A style of the page decides first (`-webkit-user-modify`), and then the attributes.
fn editable_state(dom: &Dom, n: NodeId) -> Editable {
    match element_of(dom, n).and_then(|e| dom.style(e)).map(|s| s.inherited.text.user_modify) {
        Some(UserModify::ReadOnly) => Editable::False,
        Some(UserModify::ReadWrite) => Editable::True,
        Some(UserModify::Plain) => Editable::PlaintextOnly,
        _ => attr_state(dom, n),
    }
}

/// True if the attributes make the node editable (`isContentEditable`, which does not read the style, as in Chrome).
pub(crate) fn is_attr_editable(dom: &Dom, n: NodeId) -> bool {
    attr_state(dom, n) != Editable::False
}

/// The state of the nearest element with a state, from `n` up. Without one, the document decides (`designMode`).
fn attr_state(dom: &Dom, n: NodeId) -> Editable {
    let mut cur = element_of(dom, n);
    while let Some(e) = cur {
        if let Some(state) = editable_attr(dom, e) {
            return state;
        }
        cur = dom.parent_element(e);
    }
    if dom.is_connected(n) && dom.doc_data(dom.document_of(n)).design_mode {
        Editable::True
    } else {
        Editable::False
    }
}

/// True if the user can edit the node (HTML Standard, "editable" and "editing host").
pub(crate) fn is_editable(dom: &Dom, n: NodeId) -> bool {
    editable_state(dom, n) != Editable::False
}

/// The editing host of a node: the outermost element around it that the user can edit, with no element between
/// them that the user cannot edit.
pub(crate) fn editing_host(dom: &Dom, n: NodeId) -> Option<NodeId> {
    if !is_editable(dom, n) {
        return None;
    }
    let mut host = element_of(dom, n)?;
    while let Some(p) = dom.parent_element(host) {
        if !is_editable(dom, p) {
            break;
        }
        host = p;
    }
    // In design mode the body is the place where the user edits.
    if dom.is_html(host, "html") {
        host = dom.children(host).find(|c| dom.is_html(*c, "body")).unwrap_or(host);
    }
    Some(host)
}

/// True if the editing host takes only text: `contenteditable="plaintext-only"`.
pub(crate) fn plaintext_only(dom: &Dom, n: NodeId) -> bool {
    editable_state(dom, n) == Editable::PlaintextOnly
}

// ---- The content of the selection ----

/// A step of the walk over a range.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    /// An element around the start of the range, below the common ancestor of the range. The range has only
    /// a part of it.
    Around,
    /// A node that starts in the range.
    Enter,
    /// The end of an element of an earlier `Around` or `Enter`.
    Leave,
}

/// Walks the nodes of a range in tree order. `visit` gets each node with the part of its text that is in the
/// range; for `Step::Enter` it returns false to skip the children of the node.
fn walk_range(dom: &Dom, start: Pos, end: Pos, visit: &mut dyn FnMut(NodeId, usize, usize, Step) -> bool) {
    if compare(dom, start, end) != Ordering::Less {
        return;
    }
    let root = dom.root_of(start.node);
    // The first node whose start is in the range, and the first node after the range.
    let first = match dom.text(start.node) {
        Some(_) => Some(start.node),
        None => dom.child_at(start.node, start.offset).or_else(|| dom.next_in_tree(root, start.node, true)),
    };
    let stop = match dom.text(end.node) {
        Some(_) => dom.next_in_tree(root, end.node, true),
        None => dom.child_at(end.node, end.offset).or_else(|| dom.next_in_tree(root, end.node, true)),
    };
    let Some(first) = first else { return };
    // The elements around the first node that do not contain the end of the range.
    let mut open: Vec<NodeId> = Vec::new();
    let mut around = dom.parent(first);
    while let Some(p) = around.filter(|p| dom.is_element(*p) && !dom.contains(*p, end.node)) {
        open.push(p);
        around = dom.parent(p);
    }
    open.reverse();
    for o in &open {
        visit(*o, 0, 0, Step::Around);
    }
    let mut cur = Some(first);
    while let Some(n) = cur {
        if Some(n) == stop {
            break;
        }
        // The elements that ended before this node.
        while open.last().is_some_and(|o| !dom.contains(*o, n)) {
            let o = open.pop().expect("the list has an element");
            visit(o, 0, 0, Step::Leave);
        }
        let (from, to) = match dom.text(n) {
            Some(t) => (if n == start.node { start.offset.min(t.len()) } else { 0 }, if n == end.node { end.offset.min(t.len()) } else { t.len() }),
            None => (0, 0),
        };
        let into = visit(n, from, to, Step::Enter);
        if into && dom.is_element(n) {
            open.push(n);
        }
        cur = dom.next_in_tree(root, n, !into);
    }
    while let Some(o) = open.pop() {
        visit(o, 0, 0, Step::Leave);
    }
}

/// The text of a range as the user sees it, for the clipboard of the host and for the text of a `Selection`: white space collapses as the style
/// says, a block and a `br` element start a new line, and text that has no box or that has `user-select: none`
/// is not in the result. The second result is the work, as steps of a task.
pub(crate) fn shown_text(dom: &Dom, start: Pos, end: Pos) -> (String, u64) {
    let mut steps = 0;
    let mut text = collect_text(dom, start, end, true, &mut steps);
    if text.ends_with(' ') && ends_a_line(dom, end, &mut steps) {
        text.pop();
    }
    (text, steps)
}

/// True if a collapsible space before the boundary point does not show: only white space is between the point and the
/// end of its block or a `br` element.
fn ends_a_line(dom: &Dom, at: Pos, steps: &mut u64) -> bool {
    let keeps = |n: NodeId| element_of(dom, n).and_then(|e| dom.style(e)).is_none_or(|s| s.keeps_spaces());
    if keeps(at.node) {
        return false;
    }
    // The next node, and the node whose end comes before it.
    let (mut next, mut from) = match dom.text(at.node) {
        Some(t) if !t[at.offset.min(t.len())..].trim_ascii().is_empty() => return false,
        Some(_) => (dom.next_sibling(at.node), dom.parent(at.node)),
        None => (dom.child_at(at.node, at.offset), Some(at.node)),
    };
    loop {
        *steps += 1;
        let Some(n) = next else {
            let Some(p) = from.filter(|p| dom.is_element(*p)) else { return true };
            if !dom.style(p).is_some_and(|s| s.display.is_inline_box()) {
                return true;
            }
            (next, from) = (dom.next_sibling(p), dom.parent(p));
            continue;
        };
        if let Some(t) = dom.text(n) {
            if dom.kind(n) == NodeKind::Text && (keeps(n) || !t.trim_ascii().is_empty()) {
                return false;
            }
        } else if dom.is_element(n) && !is_hidden(dom, n) {
            if dom.is_html(n, "br") || is_block(dom, n) {
                return true;
            }
            if is_atom(dom, n) || !dom.style(n).is_some_and(|s| s.display.is_inline_box()) {
                return false;
            }
            if let Some(c) = dom.first_child(n) {
                (next, from) = (Some(c), Some(n));
                continue;
            }
        }
        next = dom.next_sibling(n);
    }
}

/// The same without `text-transform`: the text that an input method edits.
pub(crate) fn text_of(dom: &Dom, start: Pos, end: Pos) -> String {
    collect_text(dom, start, end, false, &mut 0)
}

fn collect_text(dom: &Dom, start: Pos, end: Pos, transform: bool, steps: &mut u64) -> String {
    let mut out = String::new();
    // A space between two words shows, also if the range starts with it.
    let mut in_line = transform && dom.text(start.node).is_some_and(|t| t[..start.offset.min(t.len())].ends_with(|c: char| !c.is_ascii_whitespace()));
    // A line break waits until the next text: the text of a range has no line break at its end.
    let mut breaks = 0usize;
    walk_range(dom, start, end, &mut |n, from, to, step| {
        let enter = step != Step::Leave;
        *steps += 1 + (to - from) as u64 / 16;
        if let Some(text) = dom.text(n) {
            if dom.kind(n) != NodeKind::Text {
                return false;
            }
            let Some(parent) = dom.flat_parent_element(n) else { return false };
            if user_select(dom, parent) == UserSelect::None {
                return false;
            }
            let Some(style) = dom.style(parent) else { return false };
            if transform && style.visibility != Visibility::Visible {
                return false;
            }
            // Hidden text has one mark for each character of the node, as the layout gives it.
            let transform = if transform && style.inherited.text.security.mark().is_none() { style.text_transform } else { TextTransform::NONE };
            let part = transformed_part(text, from..to, transform);
            let keep = style.keeps_spaces();
            // The marks of `-webkit-text-security` are the text that the user sees. White space between blocks has none.
            let mark = mark_of(dom, parent).filter(|_| keep || !text.trim_ascii().is_empty() || (breaks == 0 && !out.is_empty()));
            for c in part.chars() {
                let c = mark.unwrap_or(c);
                let space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C');
                if space && !keep {
                    // A collapsible space goes away at the start of a line and after a space.
                    if breaks == 0 && (in_line || !out.is_empty()) && !out.ends_with([' ', '\n']) {
                        out.push(' ');
                    }
                    in_line = false;
                    continue;
                }
                if breaks > 0 {
                    while out.ends_with(' ') {
                        out.pop();
                    }
                    if !out.is_empty() {
                        out.extend(std::iter::repeat_n('\n', breaks));
                    }
                    breaks = 0;
                }
                out.push(c);
            }
            return false;
        }
        if !dom.is_element(n) {
            return true;
        }
        if step == Step::Enter && (is_hidden(dom, n) || ["script", "style", "textarea", "select", "noscript", "template"].iter().any(|name| dom.is_html(n, name))) {
            return false;
        }
        if dom.is_html(n, "br") {
            if enter {
                breaks += 1;
            }
            return false;
        }
        if is_block(dom, n) {
            // A paragraph has an empty line before it and after it, as `innerText` gives it.
            let wanted = if dom.is_html(n, "p") { 2 } else { 1 };
            breaks = breaks.max(wanted);
        } else if !enter && dom.style(n).is_some_and(|s| s.display == Display::TableCell) && !out.ends_with('\t') && dom.next_sibling(n).is_some() {
            out.push('\t');
        }
        true
    });
    // A space before the end of a block does not show.
    while breaks > 0 && out.ends_with(' ') {
        out.pop();
    }
    out
}

/// The character that hides each character of the text of an element (`-webkit-text-security`).
fn mark_of(dom: &Dom, n: NodeId) -> Option<char> {
    dom.style(n)?.inherited.text.security.mark()
}

/// The HTML of a range for the clipboard: the nodes of the range, with the tags of the elements around a part
/// of the range below the common ancestor of the range. It has no `script` element.
pub(crate) fn html_of(dom: &Dom, start: Pos, end: Pos) -> String {
    let mut out = String::new();
    walk_range(dom, start, end, &mut |n, from, to, step| {
        match dom.kind(n) {
            NodeKind::Text => {
                if let Some(text) = dom.text(n) {
                    match dom.flat_parent_element(n).and_then(|p| mark_of(dom, p)) {
                        Some(mark) => out.extend(std::iter::repeat_n(mark, text[from..to].chars().count())),
                        None => crate::html::escape_text(&text[from..to], &mut out),
                    }
                }
                false
            }
            NodeKind::Element => {
                if dom.is_html(n, "script") {
                    return false;
                }
                match step {
                    Step::Leave => crate::html::close_tag(dom, n, &mut out),
                    Step::Around => crate::html::open_tag(dom, n, &mut out),
                    Step::Enter => {
                        // An element that the range has in full is one piece, if it has no script.
                        let whole = after(dom, n).is_some_and(|a| compare(dom, a, end) != Ordering::Greater);
                        if whole && mark_of(dom, n).is_none() && !dom.descendants(n).into_iter().any(|d| dom.is_html(d, "script") || mark_of(dom, d).is_some()) {
                            crate::html::serialize_node(dom, n, &mut out);
                            return false;
                        }
                        crate::html::open_tag(dom, n, &mut out);
                    }
                }
                true
            }
            _ => false,
        }
    });
    out
}
