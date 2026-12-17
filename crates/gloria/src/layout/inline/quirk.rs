//! The line height calculation quirk (the Quirks Mode Standard, section 3.3), as Chrome does it.

use super::{IBox, Unit, VerticalAlign};
use crate::style::Direction;

/// The boxes whose `line-height` makes the line high. The other boxes have no effect on the line.
pub(super) struct Counted {
    /// The block container.
    pub(super) strut: bool,
    /// The indexes of the inline boxes.
    pub(super) boxes: Vec<usize>,
}

impl Counted {
    fn add(&mut self, b: Option<usize>) {
        match b {
            None => self.strut = true,
            Some(k) if !self.boxes.contains(&k) => self.boxes.push(k),
            Some(_) => {}
        }
    }
}

/// The border and the padding at the start and at the end of the box. A margin does not count.
fn edges(b: &IBox) -> (bool, bool) {
    let d = &b.dims;
    let (left, right) = (d.border.left + d.padding.left != 0.0, d.border.right + d.padding.right != 0.0);
    if b.b.style.direction == Direction::Rtl { (right, left) } else { (left, right) }
}

/// A box counts if it has text of its own on the line, or the start or the end of its border or of its padding. A forced
/// line break and a `wbr` element count only in a box without other content on the line. `open` has the boxes that are
/// open at the start of the line, and `content` is the first and the last unit with content: collapsible spaces outside
/// of it are not there.
pub(super) fn counted(units: &[Unit], boxes: &[IBox], open: &[usize], content: Option<(usize, usize)>) -> Counted {
    let mut out = Counted { strut: false, boxes: Vec::new() };
    // The box, and true if it has content that gives it a height.
    let mut stack: Vec<(Option<usize>, bool)> = std::iter::once((None, false)).chain(open.iter().map(|k| (Some(*k), false))).collect();
    let aligned = |v: &VerticalAlign| !matches!(v, VerticalAlign::Top | VerticalAlign::Bottom);
    for (i, u) in units.iter().enumerate() {
        let nested = stack.len() > 1;
        let Some(top) = stack.last_mut() else { break };
        match u {
            Unit::Open(k) => {
                let start = edges(&boxes[*k]).0;
                if start {
                    out.add(Some(*k));
                }
                stack.push((Some(*k), start));
            }
            Unit::Close(k) if nested => {
                let end = edges(&boxes[*k]).1;
                if end {
                    out.add(Some(*k));
                }
                let has = stack.pop().is_some_and(|b| b.1) || end;
                if let Some(parent) = stack.last_mut().filter(|_| has && aligned(&boxes[*k].style.vertical_align)) {
                    parent.1 = true;
                }
            }
            Unit::Atomic { b, .. } => top.1 |= aligned(&b.style.vertical_align),
            Unit::PairClose(_) => top.1 = true,
            Unit::Newline(..) if top.1 => {}
            Unit::Word { text, .. } if top.1 && text == "\u{200B}" => {}
            Unit::Space { collapsible: true, .. } if content.is_none_or(|(first, last)| i < first || i > last) => {}
            Unit::Newline(..) | Unit::Word { .. } | Unit::Space { .. } => {
                out.add(top.0);
                top.1 = true;
            }
            _ => {}
        }
    }
    out
}
