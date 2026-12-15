//! The boxes of the elements, for a script that asks for rectangles and used values.
//!
//! The layout slot of a node has one rectangle. This list has each fragment of each element, and the page makes it
//! at the first read after a layout (`page::Core::boxes`).

use super::fragment::{FragKind, Fragment};
use crate::dom::NodeId;
use crate::geom::{Edges, Rect};

/// One fragment of the box of an element.
#[derive(Clone, Copy, Debug)]
pub struct ElementBox {
    node: NodeId,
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

/// The fragments of all elements. The fragments of one element are together, in the order of the content.
#[derive(Debug, Default)]
pub struct Boxes(Vec<ElementBox>);

impl Boxes {
    /// Finds the fragments below `root`, the fragment of the viewport.
    pub fn new(root: &Fragment) -> Boxes {
        fn walk(f: &Fragment, ox: f32, oy: f32, out: &mut Vec<ElementBox>) {
            if crate::guard::stack_low() {
                return;
            }
            let (x, y) = (ox + f.rect.x, oy + f.rect.y);
            if let FragKind::Box(b) = &f.kind {
                if let Some(node) = b.node {
                    let rect = Rect::new(x, y, f.rect.width, f.rect.height);
                    out.push(ElementBox { node, rect, border: b.border, padding: b.padding, margin: b.margin, inset: b.inset, inline: b.inline });
                }
            }
            for c in &f.children {
                walk(c, x, y, out);
            }
        }
        let mut list = Vec::new();
        walk(root, 0.0, 0.0, &mut list);
        // The sort is stable: the fragments of one element keep their order.
        list.sort_by_key(|b| b.node);
        list.shrink_to_fit();
        Boxes(list)
    }

    /// The fragments of one element. An element without a box has none.
    pub fn of(&self, node: NodeId) -> &[ElementBox] {
        let from = self.0.partition_point(|b| b.node < node);
        let count = self.0[from..].partition_point(|b| b.node == node);
        &self.0[from..from + count]
    }

    /// The bytes of the list.
    pub fn bytes(&self) -> usize {
        self.0.capacity() * std::mem::size_of::<ElementBox>()
    }
}
