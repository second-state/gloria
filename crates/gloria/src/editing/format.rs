//! The editing commands that give the selected content a value or a block: colors, fonts, links, lists, the
//! indent, the alignment, and the block element (`document.execCommand`).
//!
//! As in `commands`, each function changes the tree with the functions of `js::node`, and no function runs a
//! script. A value of a script (a URL, a color, a font name) goes into an attribute of a new element with the
//! functions of the tree, never into HTML text: it is content, as the content of `innerHTML` is.

use super::commands::{block_of, fill_empty, has_declaration, isolate, lift, range_of, separator, split_text, split_tree, style_with_css, unwrap_from, wrap};
use super::{element_of, is_atom, is_block};
use crate::dom::{Dom, DomTree, NodeId, Pos};
use crate::js::node::{insert, remove_attribute, remove_node};
use gloria_js::{JsResult, Vm};

/// A format with a value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Valued {
    ForeColor,
    BackColor,
    FontName,
    FontSize,
}

/// A command that changes the selected content of an editing host.
pub(crate) enum Command {
    Value(Valued, String),
    Link(String),
    Unlink,
    RemoveFormat,
    /// The blocks of the selection become elements with this name.
    Block(&'static str),
    List { ordered: bool },
    Indent,
    Outdent,
    /// The value of `text-align`.
    Justify(&'static str),
    Rule,
    Image(String),
}

/// The elements that `removeFormat` takes away (the list of the editing specification).
const FORMAT_ELEMENTS: [&str; 29] = [
    "abbr", "acronym", "b", "bdi", "bdo", "big", "blink", "cite", "code", "dfn", "em", "font", "i", "ins", "kbd", "mark", "nobr", "q", "s", "samp", "small", "span", "strike", "strong", "sub", "sup", "tt",
    "u", "var",
];

/// The names that `formatBlock` takes.
pub(crate) const BLOCK_NAMES: [&str; 12] = ["address", "blockquote", "div", "h1", "h2", "h3", "h4", "h5", "h6", "p", "pre", "dd"];

/// The blocks that a command replaces by another element. Another block (a table cell, a list item) keeps its
/// element, and the new element goes into it.
fn is_plain_block(dom: &Dom, n: NodeId) -> bool {
    ["address", "div", "h1", "h2", "h3", "h4", "h5", "h6", "p", "pre", "dd", "dt"].iter().any(|name| dom.is_html(n, name))
}

/// True for a block. An element that a command made in this call has no style yet: its name says it.
fn blockish(dom: &Dom, n: NodeId) -> bool {
    const MADE: [&str; 17] = ["address", "blockquote", "dd", "div", "h1", "h2", "h3", "h4", "h5", "h6", "hr", "li", "ol", "p", "pre", "ul", "dt"];
    is_block(dom, n) || (dom.is_element(n) && dom.style(n).is_none() && MADE.iter().any(|name| dom.is_html(n, name)))
}

fn is_list(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, "ul") || dom.is_html(n, "ol")
}

/// The keyword of `font-size` for a size of the `font` element.
const FONT_SIZES: [&str; 7] = ["x-small", "small", "medium", "large", "x-large", "xx-large", "xxx-large"];

/// The size of the `font` element for a font size in pixels.
pub(crate) fn font_size_number(px: f32) -> u8 {
    [10.0, 13.0, 16.0, 18.0, 24.0, 32.0].iter().filter(|limit| px > **limit + 0.5).count() as u8 + 1
}

/// Gives a new element of a command its style. The policies of the document have no word about it.
pub(super) fn style_new(vm: &mut Vm, element: NodeId, css: &str) {
    vm.set_attr(element, "style", css);
    crate::policy::trust_style(vm, element);
}

/// The element that gives text a value.
fn value_element(vm: &mut Vm, host: NodeId, what: Valued, value: &str) -> NodeId {
    let css = style_with_css(vm, host) || what == Valued::BackColor;
    let size = value.parse::<usize>().unwrap_or(3).clamp(1, 7);
    let element = vm.create_html_element(if css { "span" } else { "font" });
    match (what, css) {
        (Valued::ForeColor, true) => style_new(vm, element, &format!("color: {value};")),
        (Valued::BackColor, _) => style_new(vm, element, &format!("background-color: {value};")),
        (Valued::FontName, true) => style_new(vm, element, &format!("font-family: {value};")),
        (Valued::FontSize, true) => style_new(vm, element, &format!("font-size: {};", FONT_SIZES[size - 1])),
        (Valued::ForeColor, false) => vm.set_attr(element, "color", value),
        (Valued::FontName, false) => vm.set_attr(element, "face", value),
        (Valued::FontSize, false) => vm.set_attr(element, "size", &size.to_string()),
    }
    element
}

/// The first node of a subtree that is in a line: a text node, a `br` element, or an element that is one piece.
fn leaves(dom: &Dom, start: Pos, end: Pos) -> Vec<NodeId> {
    let root = dom.root_of(start.node);
    let first = match dom.text(start.node) {
        Some(_) => Some(start.node),
        None => dom.child_at(start.node, start.offset).or_else(|| dom.next_in_tree(root, start.node, true)),
    };
    let stop = match dom.text(end.node) {
        Some(_) => dom.next_in_tree(root, end.node, true),
        None => dom.child_at(end.node, end.offset).or_else(|| dom.next_in_tree(root, end.node, true)),
    };
    let mut out = Vec::new();
    let mut cur = first;
    while let Some(n) = cur {
        if Some(n) == stop {
            break;
        }
        let piece = dom.is_element(n) && (is_atom(dom, n) || dom.is_html(n, "br"));
        if dom.text(n).is_some() || piece || (dom.is_element(n) && blockish(dom, n) && dom.first_child(n).is_none()) {
            out.push(n);
        }
        cur = dom.next_in_tree(root, n, piece);
    }
    out
}

/// The blocks of a range of an editing host, in tree order. Inline content that is directly in the host, or in
/// a block that has blocks too, goes into a new block first: one block for each line.
fn blocks(vm: &mut Vm, host: NodeId, start: Pos, end: Pos) -> JsResult<Vec<NodeId>> {
    let mut nodes = leaves(vm, start, end);
    if nodes.is_empty() {
        // A collapsed range: the node at the boundary point.
        let at = match vm.text(start.node) {
            Some(_) => start.node,
            None => vm.child_at(start.node, start.offset).or_else(|| start.offset.checked_sub(1).and_then(|i| vm.child_at(start.node, i))).unwrap_or(start.node),
        };
        nodes.push(at);
    }
    let mut out: Vec<NodeId> = Vec::new();
    for n in nodes {
        vm.tick(32)?;
        if !vm.contains(host, n) || n == host {
            continue;
        }
        let block = if vm.is_element(n) && blockish(vm, n) { Some(n) } else { block_of(vm, host, n) };
        let container = block.unwrap_or(host);
        // The child of the container that has the node.
        let mut top = n;
        while let Some(p) = vm.parent(top).filter(|p| *p != container) {
            top = p;
        }
        let mixed = vm.children(container).any(|c| vm.is_element(c) && blockish(vm, c));
        let found = if top != container && (block.is_none() || mixed) {
            if vm.is_element(top) && blockish(vm, top) {
                top
            } else {
                line_block(vm, container, top)?
            }
        } else {
            container
        };
        if found != host && !out.contains(&found) {
            out.push(found);
        }
    }
    Ok(out)
}

/// Puts the line of an inline child of a container into a new block. The line ends at a block and after a
/// `br` element.
fn line_block(vm: &mut Vm, container: NodeId, child: NodeId) -> JsResult<NodeId> {
    let inline = |vm: &Vm, n: NodeId| !(vm.is_element(n) && blockish(vm, n));
    let mut first = child;
    while let Some(p) = vm.prev_sibling(first).filter(|p| inline(vm, *p) && !vm.is_html(*p, "br")) {
        first = p;
    }
    let mut line = vec![first];
    let mut last = first;
    while !vm.is_html(last, "br") {
        match vm.next_sibling(last).filter(|n| inline(vm, *n)) {
            Some(n) => {
                line.push(n);
                last = n;
            }
            None => break,
        }
    }
    let block = vm.create_html_element(separator(vm, container));
    insert(vm, container, block, Some(first))?;
    for n in line {
        // The line break at the end of the line is the end of the block now.
        if vm.is_html(n, "br") && n != first {
            remove_node(vm, n)?;
        } else {
            insert(vm, block, n, None)?;
        }
    }
    Ok(block)
}

/// Replaces an element by a new element with another name. The children move, and the attributes stay behind.
/// `map` gets the two elements: a boundary point in the old element is a boundary point in the new one.
fn rename(vm: &mut Vm, old: NodeId, name: &str, map: &mut Vec<(NodeId, NodeId)>) -> JsResult<NodeId> {
    let new = vm.create_html_element(name);
    let Some(parent) = vm.parent(old) else { return Ok(old) };
    map.push((old, new));
    insert(vm, parent, new, Some(old))?;
    let children: Vec<NodeId> = vm.children(old).collect();
    for c in children {
        insert(vm, new, c, None)?;
    }
    remove_node(vm, old)?;
    Ok(new)
}

/// Puts the children of an element into a new element with a name. The new element is the only child.
fn wrap_children(vm: &mut Vm, parent: NodeId, name: &str, map: &mut Vec<(NodeId, NodeId)>) -> JsResult<NodeId> {
    let new = vm.create_html_element(name);
    map.push((parent, new));
    let children: Vec<NodeId> = vm.children(parent).collect();
    for c in children {
        insert(vm, new, c, None)?;
    }
    insert(vm, parent, new, None)?;
    Ok(new)
}

/// Puts a node into the element before it if that element has the name, or into a new element at its place.
fn into_group(vm: &mut Vm, node: NodeId, name: &str, made: &mut Vec<NodeId>) -> JsResult<NodeId> {
    if let Some(prev) = vm.prev_sibling(node).filter(|p| made.contains(p)) {
        insert(vm, prev, node, None)?;
        return Ok(prev);
    }
    let group = vm.create_html_element(name);
    wrap(vm, node, group)?;
    made.push(group);
    Ok(group)
}

/// Sets one declaration of the `style` attribute of an element. An empty value removes the declaration.
fn set_declaration(vm: &mut Vm, n: NodeId, property: &str, value: &str) -> JsResult<()> {
    let old = crate::js::collections::style_of(vm, n);
    let mut kept: Vec<String> = old
        .split(';')
        .map(str::trim_ascii)
        .filter(|d| !d.is_empty() && !d.split(':').next().is_some_and(|name| name.trim_ascii().eq_ignore_ascii_case(property)))
        .map(str::to_string)
        .collect();
    if !value.is_empty() {
        kept.push(format!("{property}: {value}"));
    }
    if kept.is_empty() {
        return remove_attribute(vm, n, "style");
    }
    crate::js::collections::set_style(vm, n, &format!("{};", kept.join("; ")))
}

/// Makes a list item a block of the editing host: the item leaves its list, and the list splits.
fn item_to_block(vm: &mut Vm, item: NodeId, map: &mut Vec<(NodeId, NodeId)>) -> JsResult<NodeId> {
    lift(vm, item)?;
    // An item of a nested list is an item of the outer list now.
    if vm.parent(item).is_some_and(|p| is_list(vm, p)) {
        return Ok(item);
    }
    if vm.parent(item).is_some_and(|p| vm.is_html(p, "li")) {
        lift(vm, item)?;
        return Ok(item);
    }
    let name = separator(vm, item);
    rename(vm, item, name, map)
}

/// True for the element of an indent: a `blockquote` element, or a `div` element with a left margin.
fn is_indent(dom: &Dom, n: NodeId) -> bool {
    dom.is_html(n, "blockquote") || (dom.is_html(n, "div") && has_declaration(dom, n, "margin-left: 40px"))
}

/// The state of a block command at a node: true if the block of the node has the command.
pub(crate) fn block_state(dom: &Dom, host: NodeId, at: NodeId, command: &Command) -> bool {
    let block = block_of(dom, host, at);
    match command {
        Command::List { ordered } => {
            let mut cur = block;
            while let Some(b) = cur.filter(|b| *b != host) {
                if dom.is_html(b, "li") {
                    return dom.parent(b).is_some_and(|l| dom.is_html(l, if *ordered { "ol" } else { "ul" }));
                }
                cur = dom.parent(b);
            }
            false
        }
        Command::Justify(value) => {
            use crate::style::{Direction, TextAlign};
            let style = block.or(Some(host)).and_then(|b| dom.style(b));
            style.is_some_and(|s| {
                let rtl = s.direction == Direction::Rtl;
                let now = match s.text_align {
                    TextAlign::Left => "left",
                    TextAlign::Right => "right",
                    TextAlign::Center | TextAlign::WebkitCenter => "center",
                    TextAlign::Justify => "justify",
                    TextAlign::Start => if rtl { "right" } else { "left" },
                    TextAlign::End => if rtl { "left" } else { "right" },
                };
                now == *value
            })
        }
        _ => false,
    }
}

/// The name of the block of a node, if `formatBlock` can make it. The empty string for another block.
pub(crate) fn block_name(dom: &Dom, host: NodeId, at: NodeId) -> &'static str {
    let mut cur = block_of(dom, host, at);
    while let Some(b) = cur.filter(|b| *b != host) {
        if let Some(name) = BLOCK_NAMES.iter().find(|name| dom.is_html(b, name)) {
            return name;
        }
        cur = dom.parent(b);
    }
    ""
}

/// The value of a format at a node: the computed style of its element.
pub(crate) fn value_of(dom: &Dom, n: NodeId, what: Valued) -> String {
    let Some(style) = element_of(dom, n).and_then(|e| dom.style(e)) else { return String::new() };
    let rgb = |c: crate::geom::Color| if c.a == 255 { format!("rgb({}, {}, {})", c.r, c.g, c.b) } else { format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, (f32::from(c.a) / 255.0 * 1000.0).round() / 1000.0) };
    match what {
        Valued::ForeColor => rgb(style.color),
        Valued::BackColor => {
            // The first background color that shows behind the text.
            let mut cur = element_of(dom, n);
            while let Some(e) = cur {
                if let Some(c) = dom.style(e).map(|s| s.background_color.resolve(s.color)).filter(|c| c.a != 0) {
                    return rgb(c);
                }
                cur = dom.parent(e).filter(|p| dom.is_element(*p));
            }
            "rgba(0, 0, 0, 0)".to_string()
        }
        Valued::FontName => style.font_family.first().cloned().unwrap_or_default(),
        Valued::FontSize => font_size_number(style.font_size).to_string(),
    }
}

/// Does a command for a range of an editing host. Returns the selection after the command, or `None` if the
/// command changed nothing.
pub(crate) fn run(vm: &mut Vm, host: NodeId, start: Pos, end: Pos, command: &Command) -> JsResult<Option<(Pos, Pos)>> {
    let mut map: Vec<(NodeId, NodeId)> = Vec::new();
    let found = change(vm, host, start, end, command, &mut map)?;
    // A boundary point in an element that the command replaced is in the new element. A point that is not in
    // the host after the command goes to the start of the host.
    let place = |vm: &Vm, mut pos: Pos| {
        for (old, new) in &map {
            if pos.node == *old {
                pos.node = *new;
            }
        }
        if vm.contains(host, pos.node) {
            Pos::new(pos.node, pos.offset.min(vm.node_length(pos.node)))
        } else {
            Pos::new(host, 0)
        }
    };
    Ok(found.map(|(a, b)| (place(vm, a), place(vm, b))))
}

fn change(vm: &mut Vm, host: NodeId, start: Pos, end: Pos, command: &Command, map: &mut Vec<(NodeId, NodeId)>) -> JsResult<Option<(Pos, Pos)>> {
    Ok(match command {
        Command::Value(what, value) => {
            let done = isolate(vm, start, end)?;
            for node in &done {
                let element = value_element(vm, host, *what, value);
                wrap(vm, *node, element)?;
            }
            (!done.is_empty()).then(|| range_of(vm, &done, start, end))
        }
        Command::Link(url) => {
            let done = isolate(vm, start, end)?;
            let mut made: Vec<NodeId> = Vec::new();
            for node in &done {
                unwrap_from(vm, host, *node, &|dom, e| dom.is_html(e, "a"))?;
                // The text nodes that are next to each other get one link.
                if let Some(prev) = vm.prev_sibling(*node).filter(|p| made.contains(p)) {
                    insert(vm, prev, *node, None)?;
                    continue;
                }
                let a = vm.create_html_element("a");
                vm.set_attr(a, "href", url);
                wrap(vm, *node, a)?;
                made.push(a);
            }
            (!done.is_empty()).then(|| range_of(vm, &done, start, end))
        }
        Command::Unlink | Command::RemoveFormat => {
            let done = if start == end && matches!(command, Command::Unlink) {
                // A collapsed selection in a link: all the text of the link.
                let mut cur = element_of(vm, start.node);
                while let Some(e) = cur.filter(|e| *e != host && !vm.is_html(*e, "a")) {
                    cur = vm.parent(e);
                }
                match cur.filter(|e| *e != host) {
                    Some(a) => vm.descendants(a).into_iter().filter(|d| vm.text(*d).is_some()).collect(),
                    None => Vec::new(),
                }
            } else {
                isolate(vm, start, end)?
            };
            let link = matches!(command, Command::Unlink);
            for node in &done {
                unwrap_from(vm, host, *node, &|dom, e| if link { dom.is_html(e, "a") } else { FORMAT_ELEMENTS.iter().any(|name| dom.is_html(e, name)) })?;
            }
            if start == end {
                (!done.is_empty()).then_some((start, end))
            } else {
                (!done.is_empty()).then(|| range_of(vm, &done, start, end))
            }
        }
        Command::Block(name) => {
            let list = blocks(vm, host, start, end)?;
            for block in &list {
                if vm.is_html(*block, name) {
                    continue;
                }
                if is_plain_block(vm, *block) || vm.is_html(*block, "blockquote") {
                    rename(vm, *block, name, map)?;
                } else {
                    wrap_children(vm, *block, name, map)?;
                }
            }
            (!list.is_empty()).then_some((start, end))
        }
        Command::List { ordered } => {
            let name = if *ordered { "ol" } else { "ul" };
            let list = blocks(vm, host, start, end)?;
            let in_list = |vm: &Vm, b: NodeId| vm.is_html(b, "li") && vm.parent(b).is_some_and(|l| vm.is_html(l, name));
            let all = !list.is_empty() && list.iter().all(|b| in_list(vm, *b));
            let mut made: Vec<NodeId> = Vec::new();
            for block in &list {
                vm.tick(64)?;
                if all {
                    // The command takes the list away.
                    item_to_block(vm, *block, map)?;
                    continue;
                }
                if in_list(vm, *block) {
                    continue;
                }
                let item = if vm.is_html(*block, "li") {
                    // An item of a list of the other kind.
                    lift(vm, *block)?;
                    *block
                } else if is_plain_block(vm, *block) {
                    rename(vm, *block, "li", map)?
                } else {
                    wrap_children(vm, *block, "li", map)?
                };
                into_group(vm, item, name, &mut made)?;
            }
            (!list.is_empty()).then_some((start, end))
        }
        Command::Indent => {
            let list = blocks(vm, host, start, end)?;
            let css = style_with_css(vm, host);
            let mut made: Vec<NodeId> = Vec::new();
            for block in &list {
                vm.tick(64)?;
                match vm.parent(*block).filter(|p| vm.is_html(*block, "li") && is_list(vm, *p)) {
                    // An item goes into a list in its list.
                    Some(parent) => {
                        let name = if vm.is_html(parent, "ol") { "ol" } else { "ul" };
                        into_group(vm, *block, name, &mut made)?;
                    }
                    None => {
                        let before = made.len();
                        let group = into_group(vm, *block, if css { "div" } else { "blockquote" }, &mut made)?;
                        if css && made.len() > before {
                            style_new(vm, group, "margin-left: 40px;");
                        }
                    }
                }
            }
            (!list.is_empty()).then_some((start, end))
        }
        Command::Outdent => {
            let list = blocks(vm, host, start, end)?;
            let mut changed = false;
            for block in &list {
                vm.tick(64)?;
                if vm.is_html(*block, "li") && vm.parent(*block).is_some_and(|p| is_list(vm, p)) {
                    item_to_block(vm, *block, map)?;
                    changed = true;
                    continue;
                }
                // The child of the nearest indent that has the block leaves the indent.
                let mut child = *block;
                let mut cur = vm.parent(child);
                while let Some(p) = cur.filter(|p| *p != host && !is_indent(vm, *p)) {
                    child = p;
                    cur = vm.parent(p);
                }
                if cur.is_some_and(|p| p != host) {
                    lift(vm, child)?;
                    changed = true;
                }
            }
            changed.then_some((start, end))
        }
        Command::Justify(value) => {
            let list = blocks(vm, host, start, end)?;
            for block in &list {
                if vm.has_attr(*block, "align") {
                    remove_attribute(vm, *block, "align")?;
                }
                set_declaration(vm, *block, "text-align", value)?;
            }
            (!list.is_empty()).then_some((start, end))
        }
        Command::Rule | Command::Image(_) => {
            let element = match command {
                Command::Image(url) => {
                    let img = vm.create_html_element("img");
                    vm.set_attr(img, "src", url);
                    img
                }
                _ => vm.create_html_element("hr"),
            };
            let pos = super::commands::delete_range(vm, host, start, end)?;
            let at = match (command, block_of(vm, host, pos.node)) {
                // A rule is a block: the block of the caret splits, and the rule goes between the two parts.
                (Command::Rule, Some(block)) if is_plain_block(vm, block) => {
                    let at = split_tree(vm, pos, block)?;
                    let parent = vm.parent(block).unwrap_or(host);
                    if at.offset >= vm.node_length(block) {
                        Pos::new(parent, vm.index_of(block) + 1)
                    } else if at.offset == 0 {
                        Pos::new(parent, vm.index_of(block))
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
                        fill_empty(vm, clone)?;
                        Pos::new(parent, vm.index_of(block) + 1)
                    }
                }
                _ => split_text(vm, pos)?,
            };
            let next = vm.child_at(at.node, at.offset);
            insert(vm, at.node, element, next)?;
            let after = Pos::new(at.node, vm.index_of(element) + 1);
            Some((after, after))
        }
    })
}
