//! `innerText`: the text of an element as the layout shows it (HTML Standard, "rendered text collection steps").
//!
//! The steps run on the children of the node in the node tree, with the boxes that the flat tree gives them:
//!
//! - A child of a shadow host that is in a slot is in the block of that slot: a change of the block between two
//!   children is a line break.
//! - A child of a shadow host without a slot, and the fallback content of a slot with assigned nodes, have no
//!   box. They give nothing.
//! - The text of a shadow tree is never in the result: a script must not read a closed shadow tree through its
//!   host.

use super::{arg, node_arg, with_core, R};
use crate::dom::{Dom, DomTree, NodeId, NodeKind};
use crate::style::{Display, Visibility, WhiteSpaceCollapse};
use gloria_js::{Value, Vm};

/// What is before the next character in its line.
#[derive(Clone, Copy, PartialEq)]
enum Last {
    /// Nothing: a space that collapses goes away.
    Start,
    /// A space that collapses. The end of the line removes it.
    Space,
    /// Such a space in a box with `visibility: hidden`. It is not in the result.
    HiddenSpace,
    Other,
}

struct Text {
    out: String,
    /// The number of line breaks that must be before the next text: the "required line break count".
    breaks: usize,
    last: Last,
}

impl Text {
    /// Ends a line.
    fn end_line(&mut self) {
        if self.last == Last::Space {
            self.out.pop();
        }
        self.last = Last::Start;
    }

    fn need_breaks(&mut self, count: usize) {
        self.end_line();
        self.breaks = self.breaks.max(count);
    }

    fn push(&mut self, c: char) {
        let breaks = std::mem::take(&mut self.breaks);
        if !self.out.is_empty() {
            self.out.extend(std::iter::repeat_n('\n', breaks));
        }
        self.out.push(c);
    }

    /// Puts a line break or a tab that is in the result, also at its start and at its end.
    fn push_break(&mut self, c: char) {
        self.end_line();
        self.push(c);
    }

    fn push_text(&mut self, text: &str, white_space: WhiteSpaceCollapse, visible: bool) {
        for c in text.chars() {
            let space = c.is_ascii_whitespace();
            let kept = match white_space {
                WhiteSpaceCollapse::Collapse => false,
                WhiteSpaceCollapse::PreserveBreaks => {
                    if c == '\n' {
                        if visible {
                            self.push_break(c);
                        }
                        self.last = Last::Start;
                        continue;
                    }
                    false
                }
                _ => true,
            };
            if space && !kept {
                if self.last == Last::Other {
                    if visible {
                        self.push(' ');
                    }
                    self.last = if visible { Last::Space } else { Last::HiddenSpace };
                }
                continue;
            }
            if visible {
                self.push(c);
            }
            self.last = if c == '\n' { Last::Start } else { Last::Other };
        }
    }
}

/// True if the content of an element never shows as text: the page paints the element, or shows another document in it.
fn has_no_text(dom: &Dom, n: NodeId) -> bool {
    ["textarea", "input", "video", "audio", "canvas", "iframe", "embed", "progress", "meter"].iter().any(|name| dom.is_html(n, name))
}

/// True if the box of `n` does not show its child `c`.
fn hides_child(dom: &Dom, n: NodeId, c: NodeId) -> bool {
    dom.style(n).is_some_and(|s| s.skips_content(s.display.is_inline_box()))
        || (dom.is_html(n, "details") && !dom.has_attr(n, "open") && dom.children(n).find(|c| dom.is_html(*c, "summary")) != Some(c))
}

/// The block of a child of a shadow host: the nearest block around its slot in the shadow tree, or the host.
fn block_of(dom: &Dom, host: NodeId, c: NodeId) -> NodeId {
    let mut at = dom.flat_parent_element(c);
    while let Some(e) = at.filter(|e| *e != host) {
        if dom.style(e).is_some_and(|s| is_block(s.display)) {
            return e;
        }
        at = dom.flat_parent_element(e);
    }
    host
}

/// True for a block-level box and for the caption of a table.
fn is_block(display: Display) -> bool {
    use Display::*;
    matches!(display, Block | Flex | Grid | ListItem | FlowRoot | Table | TableCaption | BlockRuby)
}

/// A `text` element of SVG is a block.
fn is_svg_text(dom: &Dom, n: NodeId) -> bool {
    dom.element(n).is_some_and(|e| e.name.ns == html5ever::ns!(svg) && &*e.name.local == "text")
}

fn displays(dom: &Dom, n: NodeId, test: impl Fn(Display) -> bool) -> bool {
    dom.style(n).is_some_and(|s| test(s.display))
}

/// True if a table has a row after `row`, in its row group or in a later one.
fn has_next_row(dom: &Dom, row: NodeId) -> bool {
    let is_row = |n: NodeId| displays(dom, n, |d| d == Display::TableRow);
    let after = |n: NodeId| std::iter::successors(dom.next_sibling(n), |n| dom.next_sibling(*n));
    let group = dom.parent(row).filter(|p| displays(dom, *p, |d| d != Display::TableRow && d.is_table_row_or_group()));
    after(row).any(is_row) || group.is_some_and(|g| after(g).any(|n| is_row(n) || (displays(dom, n, Display::is_table_row_or_group) && dom.children(n).any(is_row))))
}

/// The steps for the children of a node. The result is false when the tree is too deep for the stack
/// (`gloria_js::guard`).
fn walk(dom: &Dom, n: NodeId, text: &mut Text) -> bool {
    if crate::guard::stack_low() {
        return false;
    }
    if has_no_text(dom, n) {
        return true;
    }
    let host = dom.is_element(n) && dom.shadow_root(n).is_some();
    let mut last_block = None;
    for c in dom.children(n) {
        // A child without a place in the flat tree has no box.
        if dom.flat_parent(c).is_none() || hides_child(dom, n, c) {
            continue;
        }
        let is_text = dom.kind(c) == NodeKind::Text;
        if host && (is_text || displays(dom, c, |d| d != Display::None)) {
            let now = Some(block_of(dom, n, c));
            if last_block.is_some() && last_block != now {
                text.need_breaks(1);
            }
            last_block = now;
        }
        if is_text {
            let (Some(value), Some(style)) = (dom.text(c), dom.flat_parent_element(c).and_then(|p| dom.style(p))) else { continue };
            let visible = style.visibility == Visibility::Visible;
            let white_space = style.white_space_collapse;
            match style.inherited.text.security.mark() {
                // The text is the text that shows (`-webkit-text-security`).
                Some(mark) => {
                    if style.keeps_spaces() || !value.trim_ascii().is_empty() {
                        text.push_text(&mark.to_string().repeat(value.chars().count()), white_space, visible);
                    }
                }
                None => text.push_text(&crate::layout::tree::transformed_part(value, 0..value.len(), style.text_transform), white_space, visible),
            }
            continue;
        }
        let Some(style) = dom.style(c).filter(|s| dom.is_element(c) && s.display != Display::None) else { continue };
        if dom.is_html(c, "br") {
            text.push_break('\n');
            continue;
        }
        let breaks = match style.display {
            _ if dom.is_html(c, "p") => 2,
            display if is_block(display) || is_svg_text(dom, c) => 1,
            _ => 0,
        };
        if breaks > 0 {
            text.need_breaks(breaks);
        }
        let atom = matches!(style.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable);
        if atom {
            text.last = Last::Start;
        }
        if !walk(dom, c, text) {
            return false;
        }
        if breaks > 0 {
            text.need_breaks(breaks);
        }
        match style.display {
            Display::TableCell => {
                text.end_line();
                if std::iter::successors(dom.next_sibling(c), |n| dom.next_sibling(*n)).any(|n| displays(dom, n, |d| d == Display::TableCell)) {
                    text.push_break('\t');
                }
            }
            Display::TableRow => {
                text.end_line();
                if has_next_row(dom, c) {
                    text.push_break('\n');
                }
            }
            _ if atom || (breaks == 0 && has_no_text(dom, c)) || dom.is_html(c, "img") => {
                text.end_line();
                text.last = Last::Other;
            }
            _ => {}
        }
    }
    true
}

/// `$.innerText(node)`. An element that the page does not show gives its text content.
pub(super) fn inner_text(vm: &mut Vm, _this: Value, args: &[Value]) -> R {
    let n = node_arg(vm, arg(args, 0))?;
    with_core(vm, |vm, c| c.update_layout(vm));
    // The page shows the element if it and each element around it in the flat tree has a box. The options of a closed
    // list have none.
    let mut shown = vm.is_connected(n) && !vm.is_html(n, "option") && !vm.is_html(n, "optgroup");
    let mut skipped = false;
    let mut at = Some(n);
    while let Some(e) = at.filter(|_| shown) {
        shown = vm.style(e).is_some_and(|s| s.display != Display::None);
        at = match vm.flat_parent(e) {
            Some(p) if vm.is_element(p) => {
                skipped |= hides_child(vm, p, e);
                Some(p)
            }
            Some(_) => None,
            None => {
                shown &= vm.parent(e).is_none_or(|p| !vm.is_element(p));
                None
            }
        };
    }
    if !shown {
        let text = vm.text_content(n);
        return Ok(vm.str(&text));
    }
    let mut text = Text { out: String::new(), breaks: 0, last: Last::Start };
    if !skipped && !walk(vm, n, &mut text) {
        return vm.range_err("Maximum call stack size exceeded");
    }
    text.end_line();
    Ok(vm.str(&text.out))
}
