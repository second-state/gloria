//! The changes of the tree that the editing of an editing host makes: text, deletion, a new paragraph, a line
//! break, inline formats, HTML, and the history for undo and redo.
//!
//! Each function changes the tree with the functions of `js::node`, so a `MutationObserver` gets its records.
//! No function here runs a script: the page dispatches `beforeinput` before a change and `input` after it
//! (`input/rich.rs`, `js/editing.rs`).

use super::{after, before, compare, editable_attr, is_atom, is_block, Editable};
use crate::dom::{Dom, DomTree, NodeId, NodeKind, Pos};
use crate::js::node::{insert, parse_fragment_for, remove_node, set_data};
use gloria_js::{JsResult, Vm};
use std::cmp::Ordering;
use std::collections::HashMap;

// ---- Small steps ----

/// An offset in the text of a node that is not in a character: the offset of a boundary point can be in one
/// after a script changed the text.
pub(super) fn floor(text: &str, at: usize) -> usize {
    crate::input::edit::floor_boundary(text, at.min(text.len()))
}

/// Inserts a node at a boundary point that is not in a text node.
pub(super) fn insert_at(vm: &mut Vm, at: Pos, node: NodeId) -> JsResult<()> {
    let next = vm.child_at(at.node, at.offset);
    insert(vm, at.node, node, next)
}

/// Splits a text node at a boundary point. The result is the same place as a boundary point of the parent.
pub(super) fn split_text(vm: &mut Vm, pos: Pos) -> JsResult<Pos> {
    let Some(text) = vm.text(pos.node).map(str::to_string) else { return Ok(pos) };
    let Some(parent) = vm.parent(pos.node) else { return Ok(pos) };
    let index = vm.index_of(pos.node);
    let at = floor(&text, pos.offset);
    if at == 0 {
        return Ok(Pos::new(parent, index));
    }
    if at == text.len() {
        return Ok(Pos::new(parent, index + 1));
    }
    let doc = vm.document_of(pos.node);
    let right = vm.create_text_in(doc, &text[at..]);
    set_data(vm, pos.node, &text[..at])?;
    let next = vm.next_sibling(pos.node);
    insert(vm, parent, right, next)?;
    Ok(Pos::new(parent, index + 1))
}

/// Splits the elements around a boundary point, up to `until`. The result is the same place as a boundary
/// point of `until`.
pub(super) fn split_tree(vm: &mut Vm, pos: Pos, until: NodeId) -> JsResult<Pos> {
    let mut p = split_text(vm, pos)?;
    while p.node != until {
        let n = p.node;
        let Some(parent) = vm.parent(n) else { break };
        if p.offset == 0 {
            p = Pos::new(parent, vm.index_of(n));
        } else if p.offset >= vm.node_length(n) {
            p = Pos::new(parent, vm.index_of(n) + 1);
        } else {
            let clone = vm.clone_node(n, false);
            let moved: Vec<NodeId> = vm.children(n).skip(p.offset).collect();
            for m in moved {
                insert(vm, clone, m, None)?;
            }
            let next = vm.next_sibling(n);
            insert(vm, parent, clone, next)?;
            p = Pos::new(parent, vm.index_of(n) + 1);
        }
    }
    Ok(p)
}

/// The nearest block around a node that is in the editing host. `None` if the host is the nearest block.
pub(super) fn block_of(dom: &Dom, host: NodeId, n: NodeId) -> Option<NodeId> {
    let mut cur = if dom.is_element(n) { Some(n) } else { dom.parent(n) };
    while let Some(e) = cur {
        if e == host {
            return None;
        }
        if is_block(dom, e) {
            return Some(e);
        }
        cur = dom.parent(e);
    }
    None
}

/// True if the node shows nothing: an empty text node, or an inline element with only such nodes.
fn shows_nothing(dom: &Dom, n: NodeId) -> bool {
    match dom.kind(n) {
        NodeKind::Text => dom.text(n).is_none_or(str::is_empty),
        NodeKind::Element => !dom.is_html(n, "br") && !is_atom(dom, n) && !is_block(dom, n) && dom.descendants(n).into_iter().all(|d| d == n || (dom.is_element(d) && !dom.is_html(d, "br") && !is_atom(dom, d)) || dom.text(d).is_some_and(str::is_empty)),
        _ => true,
    }
}

/// Gives an empty block a `br` element, so that the block has a line for the caret.
pub(super) fn fill_empty(vm: &mut Vm, block: NodeId) -> JsResult<()> {
    if vm.children(block).all(|c| shows_nothing(vm, c)) {
        let br = vm.create_html_element("br");
        insert(vm, block, br, None)?;
    }
    Ok(())
}

/// True for a `br` element that is the last child of its parent and that only gives an empty line its
/// height: the node before it is a `br` element, a block, or nothing.
fn is_filler(dom: &Dom, br: NodeId) -> bool {
    dom.is_html(br, "br")
        && dom.next_sibling(br).is_none()
        && match dom.prev_sibling(br) {
            None => true,
            Some(p) => dom.is_html(p, "br") || is_block(dom, p),
        }
}

/// The text nodes of a range with the part of each one, without the content of the elements that the user
/// cannot edit.
pub(super) fn text_parts(dom: &Dom, start: Pos, end: Pos) -> Vec<(NodeId, usize, usize)> {
    let mut out = Vec::new();
    if compare(dom, start, end) != Ordering::Less {
        return out;
    }
    let root = dom.root_of(start.node);
    let stop = match dom.text(end.node) {
        Some(_) => dom.next_in_tree(root, end.node, true),
        None => dom.child_at(end.node, end.offset).or_else(|| dom.next_in_tree(root, end.node, true)),
    };
    let mut cur = match dom.text(start.node) {
        Some(_) => Some(start.node),
        None => dom.child_at(start.node, start.offset).or_else(|| dom.next_in_tree(root, start.node, true)),
    };
    while let Some(n) = cur {
        if Some(n) == stop {
            break;
        }
        let skip = dom.is_element(n) && (is_atom(dom, n) || editable_attr(dom, n) == Some(Editable::False));
        if let (NodeKind::Text, Some(text)) = (dom.kind(n), dom.text(n)) {
            let from = if n == start.node { floor(text, start.offset) } else { 0 };
            let to = if n == end.node { floor(text, end.offset) } else { text.len() };
            if from < to {
                out.push((n, from, to));
            }
        }
        cur = dom.next_in_tree(root, n, skip);
    }
    out
}

/// The first text node of a range that has text in the range.
pub(crate) fn first_text(dom: &Dom, start: Pos, end: Pos) -> Option<NodeId> {
    text_parts(dom, start, end).first().map(|p| p.0)
}

// ---- Deletion ----

/// The nodes that a range has in full. The two boundary points are not in text nodes.
fn whole_nodes(dom: &Dom, start: Pos, end: Pos) -> Vec<NodeId> {
    let mut common = start.node;
    while !dom.contains(common, end.node) {
        match dom.parent(common) {
            Some(p) => common = p,
            None => return Vec::new(),
        }
    }
    let mut out = Vec::new();
    let (mut node, mut index) = (start.node, start.offset);
    while node != common {
        out.extend(dom.children(node).skip(index));
        index = dom.index_of(node) + 1;
        node = dom.parent(node).expect("the node is below the common ancestor");
    }
    let first = index;
    let mut tail = Vec::new();
    let (mut node, mut index) = (end.node, end.offset);
    while node != common {
        tail.extend(dom.children(node).take(index));
        index = dom.index_of(node);
        node = dom.parent(node).expect("the node is below the common ancestor");
    }
    out.extend(dom.children(common).skip(first).take(index.saturating_sub(first)));
    out.extend(tail);
    out
}

/// Removes the content between two boundary points of an editing host, and joins the block of the end to the
/// block of the start. Returns the place of the caret.
pub(crate) fn delete_range(vm: &mut Vm, host: NodeId, start: Pos, end: Pos) -> JsResult<Pos> {
    if compare(vm, start, end) != Ordering::Less {
        return Ok(start);
    }
    let start_block = block_of(vm, host, start.node);
    let end_block = block_of(vm, host, end.node);
    if start.node == end.node {
        if let Some(text) = vm.text(start.node).map(str::to_string) {
            let (a, b) = (floor(&text, start.offset), floor(&text, end.offset));
            set_data(vm, start.node, &format!("{}{}", &text[..a], &text[b..]))?;
            return finish_delete(vm, host, start, start_block);
        }
    }
    // The parts of the text nodes at the two ends.
    let mut first = start;
    if let Some(text) = vm.text(start.node).map(str::to_string) {
        set_data(vm, start.node, &text[..floor(&text, start.offset)])?;
        first = after(vm, start.node).unwrap_or(start);
    }
    let mut last = end;
    if let Some(text) = vm.text(end.node).map(str::to_string) {
        set_data(vm, end.node, &text[floor(&text, end.offset)..])?;
        last = before(vm, end.node).unwrap_or(end);
    }
    for n in whole_nodes(vm, first, last) {
        vm.tick(16)?;
        remove_node(vm, n)?;
    }
    // The rest of the block of the end goes to the end of the block of the start.
    if start_block != end_block {
        let rest: Vec<NodeId> = match end_block.filter(|b| vm.is_connected(*b)) {
            Some(b) => vm.children(b).collect(),
            // The end is in the inline content of the host: the nodes up to the next block.
            None => {
                let from = if vm.text(end.node).is_some() { Some(end.node) } else { vm.child_at(end.node, end.offset) };
                let mut top = from.filter(|n| vm.is_connected(*n));
                while let Some(t) = top.filter(|t| vm.parent(*t) != Some(host)) {
                    top = vm.parent(t);
                }
                std::iter::successors(top, |n| vm.next_sibling(*n)).take_while(|n| !(vm.is_element(*n) && is_block(vm, *n))).collect()
            }
        };
        // A block with only the `br` element of an empty line gives nothing.
        let rest: Vec<NodeId> = if rest.len() == 1 && vm.is_html(rest[0], "br") { Vec::new() } else { rest };
        match start_block {
            Some(to) => {
                if let Some(br) = vm.last_child(to).filter(|c| vm.is_html(*c, "br")) {
                    if !rest.is_empty() || is_filler(vm, br) {
                        remove_node(vm, br)?;
                    }
                }
                for n in rest {
                    insert(vm, to, n, None)?;
                }
            }
            None => {
                // The start is in the inline content of the host: the nodes go before the block of the end.
                let mut top = end_block;
                while let Some(t) = top.filter(|t| vm.parent(*t) != Some(host)) {
                    top = vm.parent(t);
                }
                if let Some(top) = top.filter(|t| vm.is_connected(*t)) {
                    for n in rest {
                        insert(vm, host, n, Some(top))?;
                    }
                }
            }
        }
        // The block of the end is empty now. Its empty ancestors go away with it.
        let mut empty = end_block.filter(|b| vm.is_connected(*b) && vm.first_child(*b).is_none_or(|c| vm.next_sibling(c).is_none() && vm.is_html(c, "br")));
        while let Some(b) = empty {
            let parent = vm.parent(b);
            remove_node(vm, b)?;
            empty = parent.filter(|p| *p != host && Some(*p) != start_block && vm.first_child(*p).is_none());
        }
    }
    finish_delete(vm, host, start, start_block)
}

fn finish_delete(vm: &mut Vm, host: NodeId, start: Pos, block: Option<NodeId>) -> JsResult<Pos> {
    let mut caret = start;
    // An empty text node at the caret goes away, and the inline elements that are empty now with it.
    let mut cur = Some(start.node).filter(|n| vm.text(*n).is_some_and(str::is_empty));
    while let Some(n) = cur {
        let Some(parent) = vm.parent(n) else { break };
        caret = Pos::new(parent, vm.index_of(n));
        remove_node(vm, n)?;
        cur = Some(parent).filter(|p| *p != host && Some(*p) != block && !is_block(vm, *p) && vm.first_child(*p).is_none());
    }
    // An empty block, and an empty editing host, keep one line.
    fill_empty(vm, block.filter(|b| vm.is_connected(*b)).unwrap_or(host))?;
    if !vm.is_connected(caret.node) {
        caret = Pos::new(host, 0);
    }
    Ok(caret)
}

// ---- Insertion ----

/// The text with a no-break space in each place where a space does not show: at the start and at the end of
/// a line, and after a space. `prev` and `next` are the characters around the place of the text.
pub(crate) fn visible_spaces(text: &str, prev: Option<char>, next: Option<char>) -> String {
    let space = |c: Option<char>| c.is_none_or(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C'));
    let mut out = String::with_capacity(text.len());
    let mut before = prev;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let after = chars.peek().copied().or(next);
        let put = if c == ' ' && (space(before) || (chars.peek().is_none() && space(after))) { '\u{a0}' } else { c };
        out.push(put);
        before = Some(put);
    }
    out
}

/// Inserts text at a boundary point. Returns the place after the text.
pub(crate) fn insert_text(vm: &mut Vm, pos: Pos, text: &str) -> JsResult<Pos> {
    if text.is_empty() {
        return Ok(pos);
    }
    if let Some(old) = vm.text(pos.node).map(str::to_string) {
        let at = floor(&old, pos.offset);
        set_data(vm, pos.node, &format!("{}{}{}", &old[..at], text, &old[at..]))?;
        return Ok(Pos::new(pos.node, at + text.len()));
    }
    // A text node next to the place takes the text.
    let prev = pos.offset.checked_sub(1).and_then(|i| vm.child_at(pos.node, i)).filter(|n| vm.kind(*n) == NodeKind::Text);
    let next = vm.child_at(pos.node, pos.offset);
    if let Some(n) = prev {
        let old = vm.text(n).unwrap_or("").to_string();
        set_data(vm, n, &format!("{old}{text}"))?;
        return Ok(Pos::new(n, old.len() + text.len()));
    }
    if let Some(n) = next.filter(|n| vm.kind(*n) == NodeKind::Text) {
        let old = vm.text(n).unwrap_or("").to_string();
        set_data(vm, n, &format!("{text}{old}"))?;
        return Ok(Pos::new(n, text.len()));
    }
    let doc = vm.document_of(pos.node);
    let node = vm.create_text_in(doc, text);
    insert_at(vm, pos, node)?;
    // The `br` element of an empty line is not necessary now.
    if let Some(br) = next.filter(|b| is_filler_after(vm, *b, node)) {
        remove_node(vm, br)?;
    }
    Ok(Pos::new(node, text.len()))
}

/// True if `br` is the last child and only gave an empty line its height before `node` came before it.
fn is_filler_after(dom: &Dom, br: NodeId, node: NodeId) -> bool {
    dom.is_html(br, "br")
        && dom.next_sibling(br).is_none()
        && match dom.prev_sibling(node) {
            None => true,
            Some(p) => dom.is_html(p, "br") || is_block(dom, p),
        }
}

/// Inserts a line break at a boundary point. Returns the place after it.
pub(crate) fn insert_line_break(vm: &mut Vm, host: NodeId, pos: Pos) -> JsResult<Pos> {
    let at = split_text(vm, pos)?;
    let br = vm.create_html_element("br");
    insert_at(vm, at, br)?;
    // A line break at the end of a block shows no new line: a second `br` element gives the line its height.
    let block = block_of(vm, host, br).unwrap_or(host);
    let mut rest = vm.next_in_tree(block, br, true);
    while let Some(n) = rest.filter(|n| vm.text(*n).is_some_and(str::is_empty) || (vm.is_element(*n) && !vm.is_html(*n, "br") && !is_atom(vm, *n) && !is_block(vm, *n) && vm.first_child(*n).is_none())) {
        rest = vm.next_in_tree(block, n, false);
    }
    if rest.is_none() {
        let filler = vm.create_html_element("br");
        let next = vm.next_sibling(br);
        let parent = vm.parent(br).unwrap_or(at.node);
        insert(vm, parent, filler, next)?;
    }
    Ok(after(vm, br).unwrap_or(at))
}

/// Splits the block at a boundary point into two blocks (the Enter key). Returns the start of the new block.
pub(crate) fn insert_paragraph(vm: &mut Vm, host: NodeId, pos: Pos) -> JsResult<Pos> {
    match block_of(vm, host, pos.node) {
        Some(block) => {
            let at = split_tree(vm, pos, block)?;
            let clone = vm.clone_node(block, false);
            // The two blocks must not have the same id.
            if vm.has_attr(clone, "id") {
                vm.remove_attr(clone, "id");
            }
            let moved: Vec<NodeId> = vm.children(block).skip(at.offset).collect();
            for m in moved {
                insert(vm, clone, m, None)?;
            }
            let next = vm.next_sibling(block);
            let parent = vm.parent(block).unwrap_or(host);
            insert(vm, parent, clone, next)?;
            fill_empty(vm, block)?;
            fill_empty(vm, clone)?;
            Ok(Pos::new(clone, 0))
        }
        // The caret is in the inline content of the host: the rest of the line goes into a new `div` element.
        None => {
            let at = split_tree(vm, pos, host)?;
            let div = vm.create_html_element(separator(vm, host));
            let moved: Vec<NodeId> = vm.children(host).skip(at.offset).take_while(|n| !(vm.is_element(*n) && is_block(vm, *n))).collect();
            let next = moved.last().and_then(|n| vm.next_sibling(*n)).or_else(|| if moved.is_empty() { vm.child_at(host, at.offset) } else { None });
            // The line before the caret is empty: a `br` element keeps it.
            let line_empty = match at.offset.checked_sub(1).and_then(|i| vm.child_at(host, i)) {
                None => true,
                Some(p) => vm.is_html(p, "br") || (vm.is_element(p) && is_block(vm, p)),
            };
            for m in moved {
                insert(vm, div, m, None)?;
            }
            insert(vm, host, div, next)?;
            if line_empty {
                let br = vm.create_html_element("br");
                insert(vm, host, br, Some(div))?;
            }
            fill_empty(vm, div)?;
            Ok(Pos::new(div, 0))
        }
    }
}

/// Removes from a fragment what a paste must not bring into the document: the elements that run code or load
/// a document, the event handler attributes, and the URLs that run code.
pub(crate) fn sanitize(vm: &mut Vm, fragment: NodeId) {
    const REMOVED: [&str; 14] = ["script", "style", "link", "meta", "base", "iframe", "frame", "frameset", "object", "embed", "noscript", "template", "title", "applet"];
    const URLS: [&str; 8] = ["href", "src", "action", "formaction", "data", "poster", "background", "srcdoc"];
    for n in vm.descendants(fragment) {
        if n == fragment || !vm.is_element(n) || vm.parent(n).is_none() {
            continue;
        }
        let unsafe_svg = vm.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(svg) && matches!(&*e.name.local, "script" | "foreignObject" | "use" | "animate" | "set"));
        if unsafe_svg || REMOVED.iter().any(|name| vm.is_html(n, name)) {
            vm.remove(n);
            continue;
        }
        let names: Vec<html5ever::QualName> = vm.element(n).map(|e| e.attrs.iter().map(|a| a.name.clone()).collect()).unwrap_or_default();
        for name in names {
            let local = name.local.to_ascii_lowercase();
            let value: String = vm.element(n).and_then(|e| e.attr_ns(&name.ns, &name.local)).unwrap_or("").chars().filter(|c| !c.is_ascii_control() && *c != ' ').collect();
            let code = (URLS.contains(&&*local) || local.ends_with("href")) && ["javascript:", "vbscript:", "data:text/html"].iter().any(|scheme| value.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)));
            if local.starts_with("on") || code || &*local == "srcdoc" {
                vm.remove_attr_ns(n, &name.ns, &name.local);
            }
        }
    }
}

/// Inserts the children of a fragment at a boundary point. Returns the place after the last one.
pub(crate) fn insert_fragment(vm: &mut Vm, host: NodeId, pos: Pos, fragment: NodeId) -> JsResult<Pos> {
    let nodes: Vec<NodeId> = vm.children(fragment).collect();
    let (Some(first), Some(last)) = (nodes.first().copied(), nodes.last().copied()) else { return Ok(pos) };
    // Blocks do not go into a block of the host that has only inline content: the block of the caret splits.
    let blocks = nodes.iter().any(|n| vm.is_element(*n) && is_block(vm, *n));
    let at = match block_of(vm, host, pos.node).filter(|b| blocks && !vm.is_html(*b, "li") && !vm.is_html(*b, "td") && !vm.is_html(*b, "th") && !vm.is_html(*b, "blockquote") && !vm.is_html(*b, "div")) {
        Some(block) => {
            let at = split_tree(vm, pos, block)?;
            let parent = vm.parent(block).unwrap_or(host);
            if at.offset == 0 {
                Pos::new(parent, vm.index_of(block))
            } else if at.offset >= vm.node_length(block) {
                Pos::new(parent, vm.index_of(block) + 1)
            } else {
                let clone = vm.clone_node(block, false);
                if vm.has_attr(clone, "id") {
                    vm.remove_attr(clone, "id");
                }
                let moved: Vec<NodeId> = vm.children(block).skip(at.offset).collect();
                for m in moved {
                    insert(vm, clone, m, None)?;
                }
                let next = vm.next_sibling(block);
                insert(vm, parent, clone, next)?;
                Pos::new(parent, vm.index_of(block) + 1)
            }
        }
        None => split_text(vm, pos)?,
    };
    let next = vm.child_at(at.node, at.offset);
    insert(vm, at.node, fragment, next)?;
    if let Some(br) = next.filter(|b| is_filler_after(vm, *b, first)) {
        remove_node(vm, br)?;
    }
    Ok(match vm.text(last) {
        Some(text) => Pos::new(last, text.len()),
        None => after(vm, last).unwrap_or(at),
    })
}

// ---- Inline formats ----

/// An inline format of the editing commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Format {
    Bold,
    Italic,
    Underline,
    Strike,
    Subscript,
    Superscript,
}

impl Format {
    pub(crate) fn from_command(name: &str) -> Option<Format> {
        match name {
            "bold" => Some(Format::Bold),
            "italic" => Some(Format::Italic),
            "underline" => Some(Format::Underline),
            "strikethrough" => Some(Format::Strike),
            "subscript" => Some(Format::Subscript),
            "superscript" => Some(Format::Superscript),
            _ => None,
        }
    }

    /// The element that the command makes.
    fn tag(self) -> &'static str {
        match self {
            Format::Bold => "b",
            Format::Italic => "i",
            Format::Underline => "u",
            Format::Strike => "s",
            Format::Subscript => "sub",
            Format::Superscript => "sup",
        }
    }

    /// The declaration that the command makes in a `span` element while `styleWithCSS` is on.
    fn css(self) -> &'static str {
        match self {
            Format::Bold => "font-weight: bold",
            Format::Italic => "font-style: italic",
            Format::Underline => "text-decoration-line: underline",
            Format::Strike => "text-decoration-line: line-through",
            Format::Subscript => "vertical-align: sub",
            Format::Superscript => "vertical-align: super",
        }
    }

    fn is_element(self, dom: &Dom, n: NodeId) -> bool {
        let named = match self {
            Format::Bold => dom.is_html(n, "b") || dom.is_html(n, "strong"),
            Format::Italic => dom.is_html(n, "i") || dom.is_html(n, "em"),
            Format::Underline => dom.is_html(n, "u") || dom.is_html(n, "ins"),
            Format::Strike => dom.is_html(n, "s") || dom.is_html(n, "strike") || dom.is_html(n, "del"),
            Format::Subscript => dom.is_html(n, "sub"),
            Format::Superscript => dom.is_html(n, "sup"),
        };
        named || (dom.is_html(n, "span") && has_declaration(dom, n, self.css()))
    }

    pub(crate) fn input_type(self) -> &'static str {
        match self {
            Format::Bold => "formatBold",
            Format::Italic => "formatItalic",
            Format::Underline => "formatUnderline",
            Format::Strike => "formatStrikeThrough",
            Format::Subscript => "formatSubscript",
            Format::Superscript => "formatSuperscript",
        }
    }
}

/// True if the `style` attribute of an element has a declaration. The compare ignores white space and case:
/// it finds the declarations that the editing commands write.
pub(super) fn has_declaration(dom: &Dom, n: NodeId, declaration: &str) -> bool {
    let pack = |text: &str| text.chars().filter(|c| !c.is_ascii_whitespace()).map(|c| c.to_ascii_lowercase()).collect::<String>();
    let wanted = pack(declaration);
    dom.attr(n, "style").is_some_and(|style| style.split(';').any(|d| pack(d) == wanted))
}

/// True if the editing commands of the document of a node write `span` elements with styles (`styleWithCSS`).
pub(super) fn style_with_css(vm: &Vm, n: NodeId) -> bool {
    vm.doc_data(vm.document_of(n)).edits.style_with_css
}

/// The element of the format around a node, in the editing host.
fn format_element(dom: &Dom, host: NodeId, n: NodeId, format: Format) -> Option<NodeId> {
    let mut cur = dom.parent(n);
    while let Some(e) = cur.filter(|e| *e != host) {
        if format.is_element(dom, e) {
            return Some(e);
        }
        cur = dom.parent(e);
    }
    None
}

/// True if the text of a node has the format: an element of the format is around it, or its computed style
/// has the format.
fn has_format(dom: &Dom, host: NodeId, n: NodeId, format: Format) -> bool {
    if format_element(dom, host, n, format).is_some() {
        return true;
    }
    let element = if dom.is_element(n) { Some(n) } else { dom.parent(n) };
    element.and_then(|e| dom.style(e)).is_some_and(|s| match format {
        Format::Bold => s.font_weight >= 600,
        Format::Italic => s.font_style != crate::style::FontStyle::Normal,
        Format::Underline => s.decoration_lines().0 & crate::style::DecorLines::UNDERLINE != 0,
        Format::Strike => s.decoration_lines().0 & crate::style::DecorLines::LINE_THROUGH != 0,
        Format::Subscript => s.vertical_align == crate::style::VerticalAlign::Sub,
        Format::Superscript => s.vertical_align == crate::style::VerticalAlign::Super,
    })
}

/// True if all the text of a range has the format. For a collapsed range: the text at the boundary point.
pub(crate) fn format_state(dom: &Dom, host: NodeId, start: Pos, end: Pos, format: Format) -> bool {
    let parts = text_parts(dom, start, end);
    if parts.is_empty() {
        let at = if dom.text(start.node).is_some() { start.node } else { start.offset.checked_sub(1).and_then(|i| dom.child_at(start.node, i)).filter(|n| dom.text(*n).is_some()).unwrap_or(start.node) };
        return has_format(dom, host, at, format) || (dom.is_element(at) && format.is_element(dom, at) && at != host);
    }
    parts.iter().all(|(n, _, _)| has_format(dom, host, *n, format))
}

/// Moves a node out of its parent: the parent splits into the part before the node and the part after it.
pub(super) fn lift(vm: &mut Vm, node: NodeId) -> JsResult<()> {
    let Some(parent) = vm.parent(node) else { return Ok(()) };
    let Some(grand) = vm.parent(parent) else { return Ok(()) };
    let rest: Vec<NodeId> = std::iter::successors(vm.next_sibling(node), |n| vm.next_sibling(*n)).collect();
    let next = vm.next_sibling(parent);
    insert(vm, grand, node, next)?;
    if !rest.is_empty() {
        let clone = vm.clone_node(parent, false);
        if vm.has_attr(clone, "id") {
            vm.remove_attr(clone, "id");
        }
        for r in rest {
            insert(vm, clone, r, None)?;
        }
        insert(vm, grand, clone, next)?;
    }
    if vm.first_child(parent).is_none() {
        remove_node(vm, parent)?;
    }
    Ok(())
}

/// Makes each part of the text of a range a text node of its own. Returns the nodes.
pub(super) fn isolate(vm: &mut Vm, start: Pos, end: Pos) -> JsResult<Vec<NodeId>> {
    let parts = text_parts(vm, start, end);
    let mut done: Vec<NodeId> = Vec::new();
    for (node, from, to) in parts {
        vm.tick(64)?;
        let text = vm.text(node).unwrap_or("").to_string();
        let mut middle = node;
        if to < text.len() {
            split_text(vm, Pos::new(node, to))?;
        }
        if from > 0 {
            split_text(vm, Pos::new(node, from))?;
            match vm.next_sibling(node) {
                Some(n) => middle = n,
                None => continue,
            }
        }
        done.push(middle);
    }
    Ok(done)
}

/// Puts a node into a new element at the place of the node.
pub(super) fn wrap(vm: &mut Vm, node: NodeId, element: NodeId) -> JsResult<()> {
    let Some(parent) = vm.parent(node) else { return Ok(()) };
    insert(vm, parent, element, Some(node))?;
    insert(vm, element, node, None)
}

/// Moves a node out of each element around it that `is_target` names, in the editing host. Each such element
/// splits. The other elements between them stay around the node.
pub(super) fn unwrap_from(vm: &mut Vm, host: NodeId, node: NodeId, is_target: &dyn Fn(&Dom, NodeId) -> bool) -> JsResult<()> {
    let around = |vm: &Vm| {
        let mut cur = vm.parent(node);
        while let Some(e) = cur.filter(|e| *e != host) {
            if is_target(vm, e) {
                return Some(e);
            }
            cur = vm.parent(e);
        }
        None
    };
    while let Some(target) = around(vm) {
        let mut inner = node;
        while let Some(parent) = vm.parent(inner) {
            vm.tick(16)?;
            // The node leaves its parent. A copy of a parent that is not a target goes with it.
            let wrapper = (parent != target).then(|| vm.clone_node(parent, false));
            lift(vm, inner)?;
            let (Some(w), Some(grand)) = (wrapper, vm.parent(inner)) else { break };
            if vm.has_attr(w, "id") {
                vm.remove_attr(w, "id");
            }
            insert(vm, grand, w, Some(inner))?;
            insert(vm, w, inner, None)?;
            inner = w;
        }
    }
    Ok(())
}

/// The range of the text nodes that a command changed, or the range before the command.
pub(super) fn range_of(vm: &Vm, done: &[NodeId], start: Pos, end: Pos) -> (Pos, Pos) {
    match (done.first(), done.last()) {
        (Some(first), Some(last)) => (Pos::new(*first, 0), Pos::new(*last, vm.text(*last).map_or(0, str::len))),
        _ => (start, end),
    }
}

/// Gives the text of a range an inline format, or takes the format away. Returns the range of the text.
/// The function takes away only the elements of the format (`b`, `strong`, `i`, `em`, `u`, `ins`, and the
/// others of `Format::is_element`).
pub(crate) fn set_format(vm: &mut Vm, host: NodeId, start: Pos, end: Pos, format: Format, on: bool) -> JsResult<(Pos, Pos)> {
    let done = isolate(vm, start, end)?;
    let css = style_with_css(vm, host);
    for middle in &done {
        if on {
            if has_format(vm, host, *middle, format) {
                continue;
            }
            let element = if css {
                let span = vm.create_html_element("span");
                super::format::style_new(vm, span, &format!("{};", format.css()));
                span
            } else {
                vm.create_html_element(format.tag())
            };
            wrap(vm, *middle, element)?;
        } else {
            unwrap_from(vm, host, *middle, &|dom, e| format.is_element(dom, e))?;
        }
    }
    Ok(range_of(vm, &done, start, end))
}

// ---- The history ----

/// The path of a boundary point from the editing host: the numbers of the children, and the offset.
type Path = (Vec<u32>, usize);

fn path_of(dom: &Dom, host: NodeId, pos: Pos) -> Option<Path> {
    let mut steps = Vec::new();
    let mut cur = pos.node;
    while cur != host {
        steps.push(dom.index_of(cur) as u32);
        cur = dom.parent(cur)?;
    }
    steps.reverse();
    Some((steps, pos.offset))
}

fn pos_of(dom: &Dom, host: NodeId, path: &Path) -> Pos {
    let mut cur = host;
    for step in &path.0 {
        match dom.child_at(cur, *step as usize) {
            Some(c) => cur = c,
            None => return Pos::new(cur, dom.node_length(cur)),
        }
    }
    Pos::new(cur, path.1.min(dom.node_length(cur)))
}

/// The content and the selection of an editing host.
pub(crate) struct Snapshot {
    html: String,
    selection: Option<(Path, Path)>,
}

impl Snapshot {
    /// The state of a host now. `None` if the content is larger than the history keeps.
    pub(crate) fn take(dom: &Dom, host: NodeId) -> Option<Snapshot> {
        let mut html = String::new();
        crate::html::serialize_children(dom, host, &mut html);
        if html.len() > MAX_SNAPSHOT_BYTES {
            return None;
        }
        let selection = dom.selection_of(dom.document_of(host)).and_then(|(a, f)| Some((path_of(dom, host, a)?, path_of(dom, host, f)?)));
        Some(Snapshot { html, selection })
    }

    fn bytes(&self) -> usize {
        self.html.len() + self.selection.as_ref().map_or(0, |(a, f)| (a.0.len() + f.0.len()) * 4)
    }
}

/// The largest number of entries in each of the two lists of a history.
const MAX_ENTRIES: usize = 100;
/// The largest number of bytes in each of the two lists of a history, and of one entry.
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_SNAPSHOT_BYTES: usize = 1024 * 1024;
/// The largest number of editing hosts with a history.
const MAX_HOSTS: usize = 8;

/// The history of the edits of one editing host. An entry is the content and the selection of the host
/// before an edit.
#[derive(Default)]
pub(crate) struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The content after the last edit of the history. If the host has another content, a script changed it,
    /// and the history does not apply.
    current: String,
    /// The `inputType` of the last edit, or "" if the next edit starts a group.
    kind: &'static str,
}

fn limit(list: &mut Vec<Snapshot>) {
    let mut drop = list.len().saturating_sub(MAX_ENTRIES);
    let mut bytes: usize = list[drop..].iter().map(Snapshot::bytes).sum();
    while drop < list.len() && bytes > MAX_BYTES {
        bytes -= list[drop].bytes();
        drop += 1;
    }
    list.drain(..drop);
}

/// The histories of the editing hosts of a document, and the formats that the next text gets.
#[derive(Default)]
pub(crate) struct EditState {
    histories: HashMap<NodeId, History>,
    /// The formats that the user changed while the selection was collapsed: the next text gets them.
    pub(crate) pending: Vec<(Format, bool)>,
    /// The epoch of the selection for which `pending` applies.
    pub(crate) pending_epoch: u64,
    /// The commands write `span` elements with styles, not the elements of HTML (`styleWithCSS`).
    pub(crate) style_with_css: bool,
    /// The new blocks are `p` elements, not `div` elements (`defaultParagraphSeparator`).
    pub(crate) paragraphs: bool,
}

/// The name of the element of a new block of an editing host.
pub(super) fn separator(vm: &Vm, n: NodeId) -> &'static str {
    if vm.doc_data(vm.document_of(n)).edits.paragraphs {
        "p"
    } else {
        "div"
    }
}

impl EditState {
    /// The nodes that the state holds. They are roots of the collector.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.histories.keys().copied()
    }

    /// Records an edit: `before` is the state before it. Edits of one kind that insert or delete text at the
    /// caret, without another action between them, are one group.
    pub(crate) fn record(&mut self, dom: &Dom, host: NodeId, before: Option<Snapshot>, kind: &'static str) {
        let Some((before, after)) = before.zip(Snapshot::take(dom, host)) else {
            self.histories.remove(&host);
            return;
        };
        // A host that left the document has no history.
        self.histories.retain(|n, _| dom.is_connected(*n));
        if !self.histories.contains_key(&host) && self.histories.len() >= MAX_HOSTS {
            if let Some(other) = self.histories.keys().next().copied() {
                self.histories.remove(&other);
            }
        }
        let history = self.histories.entry(host).or_default();
        if history.current != before.html {
            history.undo.clear();
        }
        // The edits of one composition are one group, also the edit that removes its text.
        let removed = kind == "deleteCompositionText";
        let kind = if removed { "insertCompositionText" } else { kind };
        let grouped = matches!(kind, "insertText" | "insertCompositionText" | "deleteContentBackward" | "deleteContentForward");
        let collapsed = before.selection.as_ref().is_some_and(|(a, f)| a == f);
        if !(grouped && kind == history.kind && collapsed && !history.undo.is_empty()) {
            history.undo.push(before);
            limit(&mut history.undo);
        } else if removed && history.undo.last().is_some_and(|s| s.html == after.html) {
            // The composition changed nothing: it is not a step of the history.
            history.undo.pop();
        }
        history.redo.clear();
        history.current = after.html;
        history.kind = kind;
    }

    /// The next edit starts a group: the user moved the caret.
    pub(crate) fn end_group(&mut self) {
        for history in self.histories.values_mut() {
            history.kind = "";
        }
    }

    /// True if the host has an edit to take back (`redo` false) or to do again.
    pub(crate) fn can_step(&self, dom: &Dom, host: NodeId, redo: bool) -> bool {
        let Some(history) = self.histories.get(&host) else { return false };
        let mut html = String::new();
        crate::html::serialize_children(dom, host, &mut html);
        history.current == html && !(if redo { &history.redo } else { &history.undo }).is_empty()
    }

    /// Takes the state that a step of the history gives the host.
    fn step(&mut self, dom: &Dom, host: NodeId, redo: bool) -> Option<Snapshot> {
        let history = self.histories.get_mut(&host)?;
        let now = Snapshot::take(dom, host)?;
        if history.current != now.html {
            // A script changed the content.
            history.undo.clear();
            history.redo.clear();
            return None;
        }
        let (from, to) = if redo { (&mut history.redo, &mut history.undo) } else { (&mut history.undo, &mut history.redo) };
        let state = from.pop()?;
        to.push(now);
        limit(to);
        history.current = state.html.clone();
        history.kind = "";
        Some(state)
    }
}

/// Takes the last edit of an editing host back, or does it again: the host gets the content and the selection
/// of the entry. The nodes of the host are new nodes. Returns false if the history has no such edit.
pub(crate) fn history_step(vm: &mut Vm, host: NodeId, redo: bool) -> JsResult<bool> {
    let doc = vm.document_of(host);
    let mut edits = std::mem::take(&mut vm.doc_data_mut(doc).edits);
    let state = edits.step(vm, host, redo);
    vm.doc_data_mut(doc).edits = edits;
    let Some(state) = state else { return Ok(false) };
    // The scripts of the text do not run, as with `innerHTML`.
    let fragment = parse_fragment_for(vm, host, &state.html)?;
    crate::js::node::replace_all(vm, host, Some(fragment))?;
    let selection = state.selection.map(|(a, f)| (pos_of(vm, host, &a), pos_of(vm, host, &f)));
    vm.set_selection_of(doc, selection.or(Some((Pos::new(host, 0), Pos::new(host, 0)))));
    Ok(true)
}
