//! The boxes of the elements, for a script that asks for rectangles and used values.
//!
//! The layout slot of a node has one rectangle. This list has each fragment of each element, and the page makes it
//! at the first read after a layout (`page::Core::boxes`).

use super::fragment::{FragKind, Fragment, GridTracks};
use crate::dom::{Dom, DomTree, NodeId, Pseudo};
use crate::geom::{Edges, Rect};
use crate::style::{ComputedStyle, Content, Display};
use std::collections::HashSet;
use std::rc::Rc;

/// One fragment of the box of an element.
#[derive(Clone, Copy, Debug)]
pub struct ElementBox {
    node: NodeId,
    /// The place of the fragment in the order of the fragment tree.
    place: u32,
    /// The border box in the coordinates of the page: no scroll offset and no transform is in it.
    pub rect: Rect,
    /// The border, the padding, and the used values of the margins and of the offsets (`BoxFrag`).
    pub border: Edges,
    pub padding: Edges,
    pub margin: Edges,
    pub inset: Edges,
    /// True for a fragment of an inline box.
    pub inline: bool,
}

/// The fragments of all elements and of all text nodes. The fragments of one node are together, in the order of
/// the content.
#[derive(Debug, Default)]
pub struct Boxes {
    elements: Vec<ElementBox>,
    texts: Vec<(NodeId, Rect)>,
    /// The fragments of the pseudo-elements, with the address of the style in the slot of the element.
    pseudos: Vec<(*const ComputedStyle, ElementBox)>,
    /// The tracks of the grids.
    grids: Vec<(NodeId, Rc<[GridTracks; 2]>)>,
    /// The styles of `::details-content` that the walk found.
    contents: HashSet<*const ComputedStyle>,
    /// True if a block is in an inline element of the document: the block splits the box of that element
    /// (CSS 2.2, section 9.2.1.1).
    split: bool,
}

/// True for an element whose content continues the inline formatting context around it.
fn is_inline(style: &ComputedStyle) -> bool {
    style.display.is_inline_box() || style.display == Display::Contents
}

/// True for the style of a block in the normal flow.
fn is_block(style: &ComputedStyle) -> bool {
    let inline_level = matches!(style.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable);
    !is_inline(style) && !inline_level && style.display != Display::None && !style.is_out_of_flow() && !style.is_floating()
}

impl Boxes {
    /// Finds the fragments below `root`, the fragment of the viewport.
    pub fn new(dom: &Dom, root: &Fragment) -> Boxes {
        // The box of a pseudo-element has no node: it gets `root` in its place.
        fn walk(dom: &Dom, f: &Fragment, ox: f32, oy: f32, root: Option<NodeId>, out: &mut Boxes) {
            if crate::guard::stack_low() {
                return;
            }
            let (x, y) = (ox + f.rect.x, oy + f.rect.y);
            let rect = Rect::new(x, y, f.rect.width, f.rect.height);
            match &f.kind {
                FragKind::Text(t) => out.texts.extend(t.node.map(|n| (n, rect))),
                FragKind::Box(b) => {
                    let made = |node| ElementBox { node, place: 0, rect, border: b.border, padding: b.padding, margin: b.margin, inset: b.inset, inline: b.inline };
                    match b.node {
                        Some(node) => {
                            out.elements.push(made(node));
                            out.grids.extend(b.tracks.clone().map(|t| (node, t)));
                            out.contents.extend(dom.pseudo_style(node, Pseudo::DetailsContent).map(std::rc::Rc::as_ptr));
                        }
                        None if b.role == "control" || out.contents.contains(&std::rc::Rc::as_ptr(&b.style)) || matches!(b.style.content, Content::Items(_)) => {
                            out.pseudos.extend(root.map(|node| (std::rc::Rc::as_ptr(&b.style), made(node))));
                        }
                        None => {}
                    }
                }
                FragKind::Line => {}
            }
            for c in &f.children {
                walk(dom, c, x, y, root, out);
            }
        }
        let mut boxes = Boxes::default();
        walk(dom, root, 0.0, 0.0, dom.root_element(), &mut boxes);
        for (i, b) in boxes.elements.iter_mut().enumerate() {
            b.place = i as u32;
            boxes.split = boxes.split
                || dom.style(b.node).is_some_and(|s| is_block(s))
                    && dom.flat_parent_element(b.node).and_then(|p| dom.style(p)).is_some_and(|s| is_inline(s));
        }
        boxes.contents = HashSet::new();
        // The sort is stable: the fragments of one node keep their order.
        boxes.elements.sort_by_key(|b| b.node);
        boxes.texts.sort_by_key(|t| t.0);
        boxes.grids.sort_by_key(|g| g.0);
        boxes.pseudos.sort_by_key(|p| p.0);
        boxes.pseudos.shrink_to_fit();
        boxes.elements.shrink_to_fit();
        boxes.texts.shrink_to_fit();
        boxes
    }

    /// The columns and the rows of an element that is a grid.
    pub fn tracks(&self, node: NodeId) -> Option<&[GridTracks; 2]> {
        self.grids.binary_search_by_key(&node, |g| g.0).ok().map(|i| &*self.grids[i].1)
    }

    /// The fragments of one element. An element without a box has none.
    pub fn of(&self, node: NodeId) -> &[ElementBox] {
        let from = self.elements.partition_point(|b| b.node < node);
        let count = self.elements[from..].partition_point(|b| b.node == node);
        &self.elements[from..from + count]
    }

    /// The fragments of the pseudo-element with this style in its slot.
    pub fn of_pseudo(&self, style: *const ComputedStyle) -> Vec<ElementBox> {
        let from = self.pseudos.partition_point(|p| p.0 < style);
        self.pseudos[from..].iter().take_while(|p| p.0 == style).map(|p| p.1).collect()
    }

    /// The rectangles of an element for a script (CSSOM View, `getClientRects`), in the order of the content: its
    /// fragments, and for an inline element also the blocks that split it. Blocks that follow each other are one rectangle,
    /// because one anonymous box has them. A `br` element has the place of its line break. The number is the count of the nodes
    /// that the function visited.
    pub fn rects(&self, dom: &Dom, node: NodeId) -> (Vec<Rect>, u64) {
        let mut found: Vec<(u32, Rect, bool)> = self.of(node).iter().map(|b| (b.place, b.rect, false)).collect();
        let mut steps = 0;
        if found.is_empty() && dom.is_html(node, "br") {
            return (self.text(node).collect(), 0);
        }
        if self.split && dom.style(node).is_some_and(|s| s.display.is_inline_box()) {
            let mut work = vec![node];
            while let Some(n) = work.pop() {
                for c in dom.flat_children(n) {
                    steps += 1;
                    match dom.style(c) {
                        Some(s) if is_inline(s) => work.push(c),
                        Some(s) if is_block(s) => found.extend(self.of(c).iter().map(|b| (b.place, b.rect, true))),
                        _ => {}
                    }
                }
            }
            found.sort_by_key(|f| f.0);
            found.dedup_by(|next, block| {
                let joined = block.2 && next.2;
                if joined {
                    block.1 = block.1.union(&next.1);
                }
                joined
            });
        }
        (found.into_iter().map(|f| f.1).collect(), steps)
    }

    /// The rectangles of the fragments of one text node.
    pub fn text(&self, node: NodeId) -> impl Iterator<Item = Rect> + '_ {
        let from = self.texts.partition_point(|t| t.0 < node);
        self.texts[from..].iter().take_while(move |t| t.0 == node).map(|t| t.1)
    }

    /// The bytes of the list.
    pub fn bytes(&self) -> usize {
        self.elements.capacity() * std::mem::size_of::<ElementBox>() + self.texts.capacity() * std::mem::size_of::<(NodeId, Rect)>()
            + self.pseudos.capacity() * std::mem::size_of::<(*const ComputedStyle, ElementBox)>()
    }
}
