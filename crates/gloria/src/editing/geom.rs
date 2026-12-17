//! The places of the boundary points of a document on the screen.
//!
//! [`Map`] is a copy of the lines of the fragment tree in the coordinates of the viewport: each line has its
//! leaves (the text fragments and the elements that the selection has as one piece). A text fragment knows the
//! byte range of its text in its text node (`TextFrag::src`), so a boundary point in a text node has a place
//! in a fragment, and a point on the screen has a boundary point. The empty fragment of a forced line break
//! gives a place to the boundary point before a `br` element.
//!
//! A text fragment from right to left has its text in logical order: the place of an offset is measured from
//! the right end of the fragment. Thus the functions here are correct for bidirectional lines.
//!
//! The lines of a vertical writing mode: each function works in the plane of the writing mode of its line
//! (`Mode::plane_in`). In that plane the line is horizontal, its text starts at the left, and the next line
//! is below it. The rectangles of the map and of a `Place` are rectangles of the viewport.

use super::{after, before, compare, is_atom};
use crate::highlight::Covered;
use crate::dom::{Dom, DomTree, NodeId, Pos};
use crate::geom::{Point, Rect};
use crate::host::{FontId, TextHost};
use crate::input::edit;
use crate::layout::fragment::{FragKind, Fragment};
use crate::style::{Direction, Position};
use crate::writing::{Mode, TextFlow};
use std::cmp::Ordering;
use std::collections::HashMap;

/// A text fragment of a line.
pub(crate) struct TextLeaf {
    /// The text node, or the `br` element of the empty fragment of a forced line break.
    pub node: NodeId,
    pub src: (usize, usize),
    pub text: String,
    font: FontId,
    size: f32,
    letter_spacing: f32,
    /// The space after each space character: `word-spacing` and the space of `text-align: justify`.
    word_spacing: f32,
    pub rtl: bool,
    flow: TextFlow,
}

pub(crate) enum LeafKind {
    Text(TextLeaf),
    /// An element that the selection has as one piece (`super::is_atom`).
    Atom(NodeId),
}

pub(crate) struct Leaf {
    /// The rectangle in the viewport.
    pub rect: Rect,
    pub kind: LeafKind,
}

pub(crate) struct Line {
    pub rect: Rect,
    /// The writing mode of the block of the line.
    pub mode: Mode,
    /// The nearest box with a node around the line.
    pub block: Option<NodeId>,
    /// For a line of a ruby annotation: the block of the line that has the base.
    pub base: Option<Option<NodeId>>,
    pub leaves: Vec<Leaf>,
}

/// The boxes of one element.
#[derive(Clone, Copy)]
struct BoxInfo {
    /// The border box of the first fragment, and its content box.
    first: Rect,
    content: Rect,
    last: Rect,
    inline: bool,
    /// The writing mode of the formatting context that the box is in, and the one of its content.
    outer: Mode,
    inner: Mode,
}

/// The place of a boundary point.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    /// The rectangle of the caret in the viewport. The caret of a vertical line is horizontal.
    pub rect: Rect,
    /// The writing mode of the line of the place.
    pub mode: Mode,
    /// The line and the leaf of the place, if a leaf gives the place.
    pub leaf: Option<(usize, usize)>,
    /// The element whose box gives the place, if no leaf gives it.
    pub boxed: Option<NodeId>,
}

/// The direction of a move of the focus of the selection (`Selection.modify`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    Forward,
    Backward,
    Left,
    Right,
}

/// The size of a move of the focus of the selection (`Selection.modify`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grain {
    Character,
    Word,
    Line,
    LineBoundary,
    Paragraph,
    ParagraphBoundary,
    DocumentBoundary,
}

pub(crate) struct Map {
    pub lines: Vec<Line>,
    /// The leaves of each text node and of each `br` element.
    by_node: HashMap<NodeId, Vec<(usize, usize)>>,
    boxes: HashMap<NodeId, BoxInfo>,
}

impl Place {
    /// A caret at the distance `x` from the start side of `r`, a rectangle in the plane of `mode`, with the
    /// height `height` in that plane.
    fn caret(mode: Mode, r: Rect, x: f32, height: f32, leaf: Option<(usize, usize)>, boxed: Option<NodeId>) -> Place {
        Place { rect: mode.plane_out(Rect::new(r.x + x, r.y, 1.0, height)), mode, leaf, boxed }
    }

    /// The rectangle of the caret in the plane of its writing mode.
    fn plane(&self) -> Rect {
        self.mode.plane_in(self.rect)
    }

    /// The place of the caret along its line: the distance from the left side of the viewport in a horizontal
    /// line, and a distance on the vertical axis in a vertical line. `Map::vertical` reads this value.
    pub(crate) fn along(&self) -> f32 {
        self.plane().x
    }

    /// The distance of the caret from the start side of a rectangle of its line: from the left side, from the
    /// top side in a vertical line, and from the bottom side in a line of `sideways-lr`.
    pub(crate) fn along_in(&self, r: Rect) -> f32 {
        self.plane().x - self.mode.plane_in(r).x
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

impl TextLeaf {
    /// The pairs of an offset in the text node and the offset in the text of the fragment, for each character
    /// boundary of the range of the fragment. White space that collapsed has the offset of the next character.
    fn pairs(&self, dom: &Dom) -> Vec<(usize, usize)> {
        // Only the map of the text search has the label of a button that is an `input` element.
        let label = if dom.is_element(self.node) { crate::layout::tree::button_label(dom, self.node) } else { None };
        let all = label.as_deref().or(dom.text(self.node)).unwrap_or("");
        let end = self.src.1.min(all.len());
        let start = self.src.0.min(end);
        let mut out = vec![(start, 0)];
        if !all.is_char_boundary(start) || !all.is_char_boundary(end) {
            out.push((end, self.text.len()));
            return out;
        }
        let t = &self.text;
        let marks = t.chars().next().filter(|c| matches!(c, '\u{2022}' | '\u{25E6}' | '\u{25A0}') && all[start..end].chars().count() * c.len_utf8() == t.len());
        if let Some(mark) = marks.filter(|c| t.chars().all(|d| d == *c)) {
            // `-webkit-text-security`: each character has a mark, white space too.
            out.extend(all[start..end].char_indices().enumerate().map(|(k, (i, c))| (start + i + c.len_utf8(), (k + 1) * mark.len_utf8())));
            return out;
        }
        let mut j = 0;
        for (i, sc) in all[start..end].char_indices() {
            match t[j..].chars().next() {
                Some(tc) if sc == tc || (is_space(sc) && tc == ' ') => {
                    j += tc.len_utf8();
                }
                // White space that collapsed, and a soft hyphen: the fragment has no character for it.
                _ if is_space(sc) || sc == '\u{00AD}' => {}
                // `text-transform` gave another character.
                Some(tc) => j += tc.len_utf8(),
                None => {}
            }
            out.push((start + i + sc.len_utf8(), j));
        }
        if let Some(last) = out.last_mut() {
            last.1 = t.len();
        }
        out
    }

    /// The offset in the text of the fragment of an offset in the text node.
    fn to_display(&self, dom: &Dom, src: usize) -> usize {
        let pairs = self.pairs(dom);
        let i = pairs.partition_point(|p| p.0 <= src);
        pairs[i.saturating_sub(1)].1
    }

    /// The offset in the text node of an offset in the text of the fragment.
    fn to_src(&self, dom: &Dom, display: usize) -> usize {
        let pairs = self.pairs(dom);
        let i = pairs.partition_point(|p| p.1 < display);
        pairs.get(i).or(pairs.last()).map_or(self.src.0, |p| p.0)
    }

    /// The advance of the first `display` bytes of the text.
    fn advance(&self, host: &mut dyn TextHost, display: usize) -> f32 {
        let display = edit::floor_boundary(&self.text, display);
        if display == 0 {
            return 0.0;
        }
        let part = &self.text[..display];
        if self.flow == TextFlow::Upright {
            // Each cell of upright text has the height of the font size (`LayoutCx::measure`).
            let spaces = part.chars().filter(|c| *c == ' ' || *c == '\u{00A0}').count() as f32;
            return crate::writing::cells(part) as f32 * (self.size + self.letter_spacing) + spaces * self.word_spacing;
        }
        let mut w = host.measure(self.font, self.size, part);
        if self.letter_spacing != 0.0 {
            w += self.letter_spacing * part.chars().count() as f32;
        }
        if self.word_spacing != 0.0 {
            w += self.word_spacing * part.chars().filter(|c| *c == ' ').count() as f32;
        }
        w
    }

    /// The advance of the first `display` bytes of the text in a fragment with the width `width`. `full` is the
    /// advance of the full text. Spaces that hang at the end of a line and do not fit stay at the end of it.
    fn scaled(&self, host: &mut dyn TextHost, display: usize, full: f32, width: f32) -> f32 {
        // A tab has a fragment of its own, and the layout gives it its width.
        if self.text == "\t" {
            return if display > 0 { width } else { 0.0 };
        }
        let x = self.advance(host, display);
        if width < full && self.text.bytes().all(|b| b == b' ') {
            x.min(width)
        } else if full > 0.0 {
            x * width / full
        } else {
            x
        }
    }

    /// The distance from the left end of the fragment to an offset of its text, in the plane of the line.
    /// `width` is the width of the fragment in that plane: the sum of the widths of its words can be different from the width of the text in one piece.
    pub(crate) fn x_of(&self, host: &mut dyn TextHost, display: usize, width: f32) -> f32 {
        let full = self.advance(host, self.text.len());
        let x = self.scaled(host, display, full, width);
        if self.rtl {
            width - x
        } else {
            x
        }
    }

    /// The offset of the text that is nearest to a distance from the left end of the fragment.
    fn display_at(&self, host: &mut dyn TextHost, x: f32, width: f32) -> usize {
        let stops = edit::boundaries(&self.text);
        let full = self.advance(host, self.text.len());
        // The distance from the start of the text: from the right end in a fragment from right to left.
        let x = if self.rtl { width - x } else { x };
        let (mut low, mut high) = (0, stops.len() - 1);
        while low < high {
            let middle = (low + high).div_ceil(2);
            if self.scaled(host, stops[middle], full, width) <= x {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        if low + 1 < stops.len() {
            let (a, b) = (self.scaled(host, stops[low], full, width), self.scaled(host, stops[low + 1], full, width));
            if x - a > b - x {
                low += 1;
            }
        }
        stops[low]
    }
}

struct Walk<'a> {
    dom: &'a Dom,
    viewport_scroll: Point,
    /// For the content of a ruby annotation: `Line::base`.
    base: Option<Option<NodeId>>,
    /// `Map::build_all`.
    all: bool,
    map: Map,
}

impl Walk<'_> {
    fn walk(&mut self, f: &Fragment, off: Point, top: bool, line: Option<usize>, block: Option<NodeId>, mode: Mode) {
        if crate::guard::stack_low() {
            return;
        }
        let o = f.origin();
        let pos = Point::new(off.x + o.x, off.y + o.y);
        let rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        let mut scroll = Point::default();
        let (mut line, mut block, mut mode) = (line, block, mode);
        let base = self.base;
        match &f.kind {
            FragKind::Line => {
                self.map.lines.push(Line { rect, mode, block, base, leaves: Vec::new() });
                line = Some(self.map.lines.len() - 1);
            }
            FragKind::Text(t) => {
                // A marker and an ellipsis are not text of the document.
                let node = t.node.filter(|n| self.dom.text(*n).is_some() || (t.text.is_empty() && self.dom.is_html(*n, "br")) || (self.all && !t.text.is_empty() && self.dom.is_html(*n, "input")));
                if let (Some(l), Some(node)) = (line, node) {
                    let leaf = TextLeaf {
                        node,
                        src: (t.src.0 as usize, t.src.1 as usize),
                        text: t.text.clone(),
                        font: t.font,
                        size: t.style.font_size,
                        letter_spacing: t.style.letter_spacing + t.spread,
                        word_spacing: t.style.word_spacing + t.justify,
                        rtl: t.rtl,
                        flow: t.flow,
                    };
                    self.map.by_node.entry(node).or_default().push((l, self.map.lines[l].leaves.len()));
                    self.map.lines[l].leaves.push(Leaf { rect, kind: LeafKind::Text(leaf) });
                }
            }
            FragKind::Box(b) => {
                if b.role == "ruby-text" {
                    self.base = Some(block);
                }
                if let Some(n) = b.node {
                    let content = rect.inset(&b.border).inset(&b.padding);
                    let inline = b.inline || line.is_some();
                    let inner = if b.inline { mode } else { f.flow() };
                    self.map.boxes.entry(n).and_modify(|i| i.last = rect).or_insert(BoxInfo { first: rect, content, last: rect, inline, outer: mode, inner });
                    if let (Some(l), false) = (line, b.inline) {
                        if is_atom(self.dom, n) {
                            self.map.lines[l].leaves.push(Leaf { rect, kind: LeafKind::Atom(n) });
                        }
                    }
                }
                if !b.inline {
                    line = None;
                    block = b.node.or(block);
                    mode = f.flow();
                }
                scroll = if self.all { Point::default() } else if b.role == "viewport" { self.viewport_scroll } else { b.node.map(|n| self.dom.scroll_offset(n)).unwrap_or_default() };
            }
        }
        // The content of a piece is not text of the document.
        if !self.all && f.as_box().and_then(|b| b.node).is_some_and(|n| is_atom(self.dom, n)) {
            return;
        }
        for c in &f.children {
            // A fixed box does not scroll with the viewport.
            let fixed = top && c.as_box().is_some_and(|cb| cb.style.position == Position::Fixed);
            let child_off = if fixed { pos } else { Point::new(pos.x - scroll.x, pos.y - scroll.y) };
            self.walk(c, child_off, false, line, block, mode);
        }
        self.base = base;
    }
}

/// True if two carets are at one place of one line. The caret next to a replaced box has the height of the box.
fn same(a: &Place, b: &Place) -> bool {
    let (a, b) = (a.plane(), a.mode.plane_in(b.rect));
    (a.x - b.x).abs() < 0.5 && a.y < b.y + b.height - 0.5 && b.y < a.y + a.height - 0.5
}

impl Map {
    /// Makes the map of the fragment tree of a document. `scroll` is the scroll offset of the viewport.
    pub(crate) fn build(dom: &Dom, root: &Fragment, scroll: Point) -> Map {
        Self::make(dom, root, scroll, false)
    }

    /// The map for the text search (`crate::find`): it also has the text in the elements that the selection has as one
    /// piece (a button, for example). Its rectangles are the rectangles of the layout: no scroll offset is in them.
    pub(crate) fn build_all(dom: &Dom, root: &Fragment) -> Map {
        Self::make(dom, root, Point::default(), true)
    }

    fn make(dom: &Dom, root: &Fragment, scroll: Point, all: bool) -> Map {
        let map = Map { lines: Vec::new(), by_node: HashMap::new(), boxes: HashMap::new() };
        let mut walk = Walk { dom, viewport_scroll: scroll, base: None, all, map };
        walk.walk(root, Point::default(), true, None, None, Mode::Htb);
        walk.map
    }

    fn leaf(&self, at: (usize, usize)) -> &Leaf {
        &self.lines[at.0].leaves[at.1]
    }

    fn text_leaf(&self, at: (usize, usize)) -> Option<&TextLeaf> {
        match &self.leaf(at).kind {
            LeafKind::Text(t) => Some(t),
            LeafKind::Atom(_) => None,
        }
    }

    /// The leaves of a text node, in the order of its text.
    fn leaves_of(&self, n: NodeId) -> Vec<(usize, usize)> {
        let mut list = self.by_node.get(&n).cloned().unwrap_or_default();
        list.sort_by_key(|at| self.text_leaf(*at).map_or((0, 0), |t| t.src));
        list
    }

    /// True for a text node with a fragment.
    fn has_text(&self, dom: &Dom, n: NodeId) -> bool {
        dom.text(n).is_some() && self.by_node.contains_key(&n)
    }

    /// True for a `br` element with the fragment of its line break, and for an element that is one piece.
    fn is_piece(&self, dom: &Dom, n: NodeId) -> bool {
        (dom.is_html(n, "br") && self.by_node.contains_key(&n)) || (is_atom(dom, n) && self.boxes.contains_key(&n))
    }

    fn text_place(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos) -> Option<Place> {
        let leaves = self.leaves_of(pos.node);
        // The last fragment that has the offset: the place at a soft line break is at the start of the later line.
        let at = leaves
            .iter()
            .rev()
            .find(|at| self.text_leaf(**at).is_some_and(|t| t.src.0 <= pos.offset && pos.offset <= t.src.1))
            .or_else(|| leaves.iter().rev().find(|at| self.text_leaf(**at).is_some_and(|t| t.src.1 < pos.offset)))
            .or(leaves.first())
            .copied()?;
        // Two fragments of the line can have the offset, at a change of the direction of the text. The place
        // is in the fragment that has the direction of the block (the same rule as other browsers).
        let base = Self::is_rtl(dom, self.lines[at.0].block);
        let has = |o: &(usize, usize)| o.0 == at.0 && self.text_leaf(*o).is_some_and(|t| t.src.0 <= pos.offset && pos.offset <= t.src.1 && t.rtl == base);
        let at = if self.text_leaf(at).is_some_and(|t| t.rtl != base) { leaves.iter().rev().find(|o| has(o)).copied().unwrap_or(at) } else { at };
        let leaf = self.leaf(at);
        let t = self.text_leaf(at)?;
        let offset = pos.offset.clamp(t.src.0, t.src.1);
        let mode = self.lines[at.0].mode;
        let r = mode.plane_in(leaf.rect);
        let x = t.x_of(host, t.to_display(dom, offset), r.width);
        Some(Place::caret(mode, r, x, r.height, Some(at), None))
    }

    /// The place of the start (`end` false) or of the end of a child, if the child has a place of its own.
    /// `Err` has the boundary point in a block child where the search goes on.
    fn child_place(&self, dom: &Dom, host: &mut dyn TextHost, c: NodeId, end: bool) -> Option<Result<Place, Pos>> {
        if self.has_text(dom, c) {
            let leaves = self.leaves_of(c);
            let at = if end { leaves.last() } else { leaves.first() }?;
            let t = self.text_leaf(*at)?;
            return self.text_place(dom, host, Pos::new(c, if end { t.src.1 } else { t.src.0 })).map(Ok);
        }
        if dom.is_html(c, "br") {
            let at = *self.by_node.get(&c)?.first()?;
            let mode = self.lines[at.0].mode;
            let r = mode.plane_in(self.leaf(at).rect);
            return Some(Ok(Place::caret(mode, r, 0.0, r.height, Some(at), None)));
        }
        let info = self.boxes.get(&c)?;
        if info.inline || is_atom(dom, c) {
            let rtl = dom.style(c).is_some_and(|s| s.direction == Direction::Rtl);
            let r = info.outer.plane_in(if end { info.last } else { info.first });
            let x = if end != rtl { r.width } else { 0.0 };
            return Some(Ok(Place::caret(info.outer, r, x, r.height, None, Some(c))));
        }
        Some(Err(Pos::new(c, if end { dom.node_length(c) } else { 0 })))
    }

    /// The place of a boundary point: the rectangle of a caret there. `None` if the point has no box near it.
    pub(crate) fn place(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos) -> Option<Place> {
        let mut pos = pos;
        // Each turn goes one level down into a block.
        'outer: for _ in 0..4096 {
            if dom.text(pos.node).is_some() {
                if self.by_node.contains_key(&pos.node) {
                    return self.text_place(dom, host, pos);
                }
                pos = before(dom, pos.node)?;
            }
            let children: Vec<NodeId> = dom.children(pos.node).collect();
            let at = pos.offset.min(children.len());
            // The child after the point, the child before it, and then the children farther away.
            let order = (at..children.len()).take(1).map(|i| (i, false)).chain((0..at).rev().take(1).map(|i| (i, true))).chain((at + 1..children.len()).map(|i| (i, false))).chain((0..at.saturating_sub(1)).rev().map(|i| (i, true)));
            for (i, end) in order {
                match self.child_place(dom, host, children[i], end) {
                    Some(Ok(place)) => return Some(place),
                    Some(Err(inner)) => {
                        pos = inner;
                        continue 'outer;
                    }
                    None => {}
                }
            }
            // The node has no child with a place: the start of its own content box.
            let info = self.boxes.get(&pos.node)?;
            let style = dom.style(pos.node)?;
            let rect = info.inner.plane_in(if info.inline { info.first } else { info.content });
            let height = if info.inline { rect.height } else { style.line_height_px(style.font_size * 1.2).max(1.0).min(rect.height.max(style.font_size)) };
            let x = if style.direction == Direction::Rtl { rect.width } else { 0.0 };
            return Some(Place::caret(info.inner, rect, x, height, None, Some(pos.node)));
        }
        None
    }

    /// The boundary point at the start of a leaf in logical order, and the one at its end.
    fn leaf_ends(&self, dom: &Dom, leaf: &Leaf) -> Option<(Pos, Pos)> {
        match &leaf.kind {
            LeafKind::Text(t) if dom.text(t.node).is_some() => Some((Pos::new(t.node, t.src.0), Pos::new(t.node, t.src.1))),
            // The fragment of a `br` element: the place is before the element.
            LeafKind::Text(t) => before(dom, t.node).map(|p| (p, p)),
            LeafKind::Atom(n) => before(dom, *n).zip(after(dom, *n)),
        }
    }

    /// The boundary point of a line that is nearest to the place `x` along the line, in the plane of the line.
    fn line_pos(&self, dom: &Dom, host: &mut dyn TextHost, line: usize, x: f32) -> Option<Pos> {
        let leaves = &self.lines[line].leaves;
        let mode = self.lines[line].mode;
        let distance = |l: &Leaf| {
            let r = mode.plane_in(l.rect);
            if x < r.x {
                r.x - x
            } else if x > r.right() {
                x - r.right()
            } else {
                0.0
            }
        };
        let leaf = leaves.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        let rect = mode.plane_in(leaf.rect);
        match &leaf.kind {
            LeafKind::Text(t) if dom.text(t.node).is_some() && !t.text.is_empty() => {
                let display = t.display_at(host, x - rect.x, rect.width);
                Some(Pos::new(t.node, t.to_src(dom, display)))
            }
            _ => {
                let (start, end) = self.leaf_ends(dom, leaf)?;
                Some(if x > rect.x + rect.width / 2.0 { end } else { start })
            }
        }
    }

    /// The lines whose block is `root` or is in `root`. Without lines there, the lines of the nearest element
    /// around `root` that has lines.
    fn lines_in(&self, dom: &Dom, root: Option<NodeId>, strict: bool) -> Vec<usize> {
        let mut root = root;
        loop {
            let found: Vec<usize> = (0..self.lines.len())
                .filter(|i| !self.lines[*i].leaves.is_empty())
                .filter(|i| match (root, self.lines[*i].block) {
                    (None, _) => true,
                    // An element that has a base and its annotation, and not the block around them, is inline: its
                    // lines are the lines of that block.
                    (Some(r), Some(b)) => {
                        dom.composed_contains(r, b)
                            && self.lines[*i].base.is_none_or(|around| dom.composed_contains(b, r) || around.is_none_or(|a| dom.composed_contains(r, a)))
                    }
                    (Some(_), None) => false,
                })
                .collect();
            if !found.is_empty() || root.is_none() || strict {
                return found;
            }
            root = root.and_then(|r| dom.flat_parent_element(r));
        }
    }

    /// The boundary point that is nearest to a point of the viewport. `within` is the element at the point: the
    /// search prefers its lines. With `strict`, the search uses only its lines.
    pub(crate) fn position_at(&self, dom: &Dom, host: &mut dyn TextHost, x: f32, y: f32, within: Option<NodeId>, strict: bool) -> Option<Pos> {
        let lines = self.lines_in(dom, within, strict);
        // The point in the plane of a line.
        let point = |i: usize| self.lines[i].mode.plane_in(Rect::new(x, y, 0.0, 0.0));
        let line = lines.into_iter().min_by(|a, b| {
            let d = |i: &usize| {
                let r = self.lines[*i].mode.plane_in(self.lines[*i].rect);
                let Rect { x, y, .. } = point(*i);
                let dy = if y < r.y { r.y - y } else if y >= r.bottom() { y - r.bottom() + 0.01 } else { 0.0 };
                let dx = if x < r.x { r.x - x } else if x > r.right() { x - r.right() } else { 0.0 };
                (dy, dx)
            };
            let (da, db) = (d(a), d(b));
            // A point in the line of a ruby annotation is in the line of the base too.
            da.0.total_cmp(&db.0).then(da.1.total_cmp(&db.1)).then(self.lines[*a].base.is_none().cmp(&self.lines[*b].base.is_none()))
        });
        match line {
            Some(line) => self.line_pos(dom, host, line, point(line).x).map(|p| self.canon(dom, host, p)),
            // No line: the start of the element.
            None => within.map(|w| Pos::new(w, 0)).filter(|p| self.place(dom, host, *p).is_some()),
        }
    }

    /// The same boundary point in the form that editing prefers: in a text node, and before a `br` element.
    pub(crate) fn canon(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos) -> Pos {
        if dom.text(pos.node).is_some() {
            return pos;
        }
        let Some(here) = self.place(dom, host, pos) else { return pos };
        let next = dom.child_at(pos.node, pos.offset);
        let prev = pos.offset.checked_sub(1).and_then(|i| dom.child_at(pos.node, i));
        for (c, end) in [(next, false), (prev, true)] {
            let Some(c) = c.filter(|c| self.has_text(dom, *c)) else { continue };
            let leaves = self.leaves_of(c);
            let Some(t) = (if end { leaves.last() } else { leaves.first() }).and_then(|at| self.text_leaf(*at)) else { continue };
            let p = Pos::new(c, if end { t.src.1 } else { t.src.0 });
            if self.place(dom, host, p).is_some_and(|r| same(&r, &here)) {
                return p;
            }
        }
        if let Some(c) = prev.filter(|c| dom.is_html(*c, "br")) {
            let p = Pos::new(pos.node, pos.offset - 1);
            if next.is_none() && self.by_node.contains_key(&c) && self.place(dom, host, p).is_some_and(|r| same(&r, &here)) {
                return p;
            }
        }
        pos
    }

    /// The next boundary point with a leaf in tree order (`forward`), or the one before, in the subtree of
    /// `root`. `first` is true for a move from the point: with false, a leaf at the point is a result.
    /// The result can have the same place on the screen as `pos`.
    fn advance(&self, dom: &Dom, pos: Pos, forward: bool, root: NodeId, mut first: bool) -> Option<Pos> {
        let mut cur = pos;
        // Each turn moves over one node.
        for _ in 0..1_000_000 {
            if let Some(text) = dom.text(cur.node) {
                if first && self.by_node.contains_key(&cur.node) {
                    let ranges: Vec<(usize, usize)> = self.leaves_of(cur.node).iter().filter_map(|at| self.text_leaf(*at).map(|t| t.src)).collect();
                    let offset = edit::floor_boundary(text, cur.offset);
                    if forward && offset < text.len() {
                        let o = edit::next_boundary(text, offset);
                        if ranges.iter().any(|r| r.0 <= o && o <= r.1) {
                            return Some(Pos::new(cur.node, o));
                        }
                        if let Some(r) = ranges.iter().find(|r| r.0 > offset) {
                            return Some(Pos::new(cur.node, r.0));
                        }
                    }
                    if !forward && offset > 0 {
                        let o = edit::prev_boundary(text, offset);
                        if ranges.iter().any(|r| r.0 <= o && o <= r.1) {
                            return Some(Pos::new(cur.node, o));
                        }
                        if let Some(r) = ranges.iter().rev().find(|r| r.1 < offset) {
                            return Some(Pos::new(cur.node, r.1));
                        }
                    }
                }
                if cur.node == root {
                    return None;
                }
                cur = if forward { after(dom, cur.node)? } else { before(dom, cur.node)? };
                first = false;
                continue;
            }
            let child = if forward { dom.child_at(cur.node, cur.offset) } else { cur.offset.checked_sub(1).and_then(|i| dom.child_at(cur.node, i)) };
            let Some(c) = child else {
                if cur.node == root {
                    return None;
                }
                cur = if forward { after(dom, cur.node)? } else { before(dom, cur.node)? };
                first = false;
                continue;
            };
            let past = Pos::new(cur.node, if forward { cur.offset + 1 } else { cur.offset - 1 });
            if self.has_text(dom, c) {
                let leaves = self.leaves_of(c);
                let t = (if forward { leaves.first() } else { leaves.last() }).and_then(|at| self.text_leaf(*at))?;
                return Some(Pos::new(c, if forward { t.src.0 } else { t.src.1 }));
            }
            if self.is_piece(dom, c) {
                // The point before the piece is a result when the search came to it. Then the search goes past it.
                return Some(if first { past } else { cur });
            }
            cur = if dom.is_element(c) && !is_atom(dom, c) && dom.style(c).is_some() { Pos::new(c, if forward { 0 } else { dom.node_length(c) }) } else { past };
            first = false;
        }
        None
    }

    /// The first boundary point with a place in the subtree of `root`, or the last one.
    pub(crate) fn edge(&self, dom: &Dom, host: &mut dyn TextHost, root: NodeId, end: bool) -> Pos {
        let start = Pos::new(root, if end { dom.node_length(root) } else { 0 });
        match self.advance(dom, start, !end, root, false) {
            Some(p) => self.canon(dom, host, p),
            None => start,
        }
    }

    /// The boundary point one place after `pos` in logical order (`forward`), or one place before it. The
    /// result has another place on the screen. `None` at the end of `root`.
    pub(crate) fn step(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos, forward: bool, root: NodeId) -> Option<Pos> {
        let here = self.place(dom, host, pos);
        let mut cur = pos;
        for _ in 0..100_000 {
            cur = self.advance(dom, cur, forward, root, true)?;
            let Some(place) = self.place(dom, host, cur) else { continue };
            if here.is_none_or(|h| !same(&h, &place)) {
                return Some(self.canon(dom, host, cur));
            }
        }
        None
    }

    /// The boundary points of a line with their places along the line, in the subtree of `root`.
    fn line_stops(&self, dom: &Dom, host: &mut dyn TextHost, line: usize, root: NodeId) -> Vec<(f32, Pos)> {
        let mut out = Vec::new();
        for leaf in &self.lines[line].leaves {
            let mut points = Vec::new();
            match &leaf.kind {
                LeafKind::Text(t) if dom.text(t.node).is_some() && !t.text.is_empty() => {
                    points.extend(t.pairs(dom).into_iter().map(|p| Pos::new(t.node, p.0)));
                }
                _ => {
                    if let Some((a, b)) = self.leaf_ends(dom, leaf) {
                        points.extend([a, b]);
                    }
                }
            }
            for p in points {
                if !dom.composed_contains(root, p.node) {
                    continue;
                }
                // The place at a soft line break is on the later line: it is not a stop of this line.
                if let Some(place) = self.place(dom, host, p).filter(|place| place.leaf.is_none_or(|at| at.0 == line)) {
                    out.push((place.along(), p));
                }
            }
        }
        out
    }

    fn is_rtl(dom: &Dom, n: Option<NodeId>) -> bool {
        n.and_then(|n| super::element_of(dom, n)).and_then(|e| dom.style(e)).is_some_and(|s| s.direction == Direction::Rtl)
    }

    /// The boundary point one place at the right of `pos` on the screen (`right`), or at the left. In a vertical
    /// line, `right` is the direction from the start side of the line to its end side for text from left to
    /// right: down, and up for `sideways-lr`. In a line
    /// with text of the two directions, the move follows the screen, not the order of the text. At the end
    /// of a line the move goes to the next line or to the line before, as the direction of the block says.
    pub(crate) fn visual_step(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos, right: bool, root: NodeId) -> Option<Pos> {
        let place = self.place(dom, host, pos)?;
        let Some(line) = self.line_of(dom, &place, root) else {
            return self.step(dom, host, pos, right != Self::is_rtl(dom, Some(pos.node)), root);
        };
        let here = place.along();
        let gap = |x: f32| if right { x - here } else { here - x };
        let stops = self.line_stops(dom, host, line, root);
        if let Some(s) = stops.iter().filter(|s| gap(s.0) > 0.5).min_by(|a, b| gap(a.0).total_cmp(&gap(b.0))) {
            return Some(self.canon(dom, host, s.1));
        }
        let forward = right != Self::is_rtl(dom, self.lines[line].block);
        let lines = self.lines_in(dom, Some(root), true);
        let at = lines.iter().position(|i| *i == line)?;
        if self.lines[line].base.is_some() {
            // The text after an annotation is on the line of the base.
            return self.step(dom, host, pos, forward, root);
        }
        let text = |i: &&usize| self.lines[**i].base.is_none();
        let next = if forward { lines[at + 1..].iter().find(text) } else { lines[..at].iter().rev().find(text) }.copied()?;
        // The move comes into the other line at its start in the order of the text, or at its end.
        let stops = self.line_stops(dom, host, next, root).into_iter().map(|s| s.1);
        let to = if forward { stops.min_by(|a, b| compare(dom, *a, *b)) } else { stops.max_by(|a, b| compare(dom, *a, *b)) }?;
        Some(self.canon(dom, host, to))
    }

    /// The first boundary point of the paragraph of `pos`, or the last one (`end`). A paragraph is the lines of
    /// one block.
    fn paragraph_edge(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos, end: bool, root: NodeId) -> Option<Pos> {
        let place = self.place(dom, host, pos)?;
        let block = self.lines[self.line_of(dom, &place, root)?].block;
        let ends = self.lines_in(dom, Some(root), true).into_iter().filter(|i| self.lines[*i].block == block).flat_map(|i| self.lines[i].leaves.iter()).filter_map(|l| self.leaf_ends(dom, l));
        let found = if end { ends.map(|e| e.1).max_by(|a, b| compare(dom, *a, *b)) } else { ends.map(|e| e.0).min_by(|a, b| compare(dom, *a, *b)) }?;
        Some(self.canon(dom, host, found))
    }

    /// The boundary point in the next paragraph (`down`) or in the paragraph before, at the horizontal place of
    /// `pos`. Without such a paragraph: the edge of the paragraph of `pos`.
    fn paragraph_step(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos, down: bool, root: NodeId) -> Option<Pos> {
        let place = self.place(dom, host, pos)?;
        let block = self.lines[self.line_of(dom, &place, root)?].block;
        let mut cur = pos;
        for _ in 0..self.lines.len() {
            let Some(next) = self.vertical(dom, host, cur, down, place.along(), root) else { break };
            if next == cur {
                break;
            }
            cur = next;
            let line = self.place(dom, host, cur).and_then(|p| self.line_of(dom, &p, root));
            if line.is_some_and(|i| self.lines[i].block != block) {
                return Some(cur);
            }
        }
        self.paragraph_edge(dom, host, pos, down, root)
    }

    /// The boundary point that a move of the focus of the selection gives (`Selection.modify`). `Left` and
    /// `Right` are directions on the screen. `None` if the move has no place to go to.
    pub(crate) fn moved(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos, way: Way, grain: Grain, root: NodeId) -> Option<Pos> {
        // The direction in the order of the text, for the moves that have no visual form.
        let forward = match way {
            Way::Forward => true,
            Way::Backward => false,
            Way::Left | Way::Right => (way == Way::Right) != Self::is_rtl(dom, Some(pos.node)),
        };
        // A move by lines goes down for `forward` and for `right`.
        let down = matches!(way, Way::Forward | Way::Right);
        match grain {
            Grain::Character => match way {
                Way::Left | Way::Right => self.visual_step(dom, host, pos, way == Way::Right, root),
                _ => self.step(dom, host, pos, forward, root),
            },
            Grain::Word => self.word(dom, host, pos, forward, root),
            Grain::Line => {
                let x = self.place(dom, host, pos)?.along();
                Some(self.vertical(dom, host, pos, down, x, root).unwrap_or_else(|| self.edge(dom, host, root, down)))
            }
            Grain::LineBoundary => self.line_edge(dom, host, pos, forward, root),
            Grain::Paragraph => self.paragraph_step(dom, host, pos, down, root),
            Grain::ParagraphBoundary => self.paragraph_edge(dom, host, pos, forward, root),
            Grain::DocumentBoundary => Some(self.edge(dom, host, root, forward)),
        }
    }

    /// The boundary point one word after `pos`, or one word before it.
    pub(crate) fn word(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos, forward: bool, root: NodeId) -> Option<Pos> {
        if let Some(text) = dom.text(pos.node).filter(|_| self.by_node.contains_key(&pos.node)) {
            let offset = edit::floor_boundary(text, pos.offset);
            let to = if forward { edit::next_word(text, offset) } else { edit::prev_word(text, offset) };
            let visible = self.leaves_of(pos.node).iter().filter_map(|at| self.text_leaf(*at)).any(|t| t.src.0 <= to && to <= t.src.1);
            if to != offset && visible {
                return Some(Pos::new(pos.node, to));
            }
        }
        let next = self.step(dom, host, pos, forward, root)?;
        // The move came into a new text: it goes on to the end of the first word there.
        match dom.text(next.node) {
            Some(text) if next.node != pos.node => {
                let to = if forward { edit::next_word(text, next.offset) } else { edit::prev_word(text, next.offset) };
                let moved_over_space = if forward { text[next.offset..to].chars().all(is_space) } else { text[to..next.offset].chars().all(is_space) };
                Some(if moved_over_space { next } else { Pos::new(next.node, to) })
            }
            _ => Some(next),
        }
    }

    /// The line of a place: the line of its leaf, or the line with leaves that has the middle of its rectangle.
    fn line_of(&self, dom: &Dom, place: &Place, root: NodeId) -> Option<usize> {
        if let Some((line, _)) = place.leaf {
            return Some(line);
        }
        self.lines_in(dom, Some(root), true).into_iter().find(|i| {
            let mode = self.lines[*i].mode;
            let (r, c) = (mode.plane_in(self.lines[*i].rect), mode.plane_in(place.rect));
            let (x, y) = (c.x, c.y + c.height / 2.0);
            r.y <= y && y < r.bottom() && r.x - 0.5 <= x && x <= r.right() + 0.5
        })
    }

    /// The boundary point one line above `pos` (`down` false) or below it, at the place `x` along the line
    /// (`Place::along`). In a vertical writing mode, the line below is the next line of the block: the line at
    /// the left for `vertical-rl`. `None` if `root` has no line there.
    pub(crate) fn vertical(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos, down: bool, x: f32, root: NodeId) -> Option<Pos> {
        let place = self.place(dom, host, pos)?;
        let own_line = self.line_of(dom, &place, root);
        // All lines in the plane of the line of the place.
        let mode = own_line.map_or(place.mode, |i| self.lines[i].mode);
        let plane = |i: usize| mode.plane_in(self.lines[i].rect);
        let own = own_line.map(plane).unwrap_or(mode.plane_in(place.rect));
        let lines = self.lines_in(dom, Some(root), true);
        let distance = |i: usize| {
            let r = plane(i);
            if down {
                r.y - own.bottom()
            } else {
                own.y - r.bottom()
            }
        };
        let side = |i: usize| {
            let r = plane(i);
            if x < r.x {
                r.x - x
            } else if x > r.right() {
                x - r.right()
            } else {
                0.0
            }
        };
        // The lines of the nearest row above or below. The lines of one row of columns have the same distance:
        // the line at the horizontal place wins.
        let beyond: Vec<usize> = lines.iter().copied().filter(|i| distance(*i) >= -0.5).collect();
        let nearest = beyond.iter().map(|i| distance(*i)).fold(f32::INFINITY, f32::min);
        let line = beyond.into_iter().filter(|i| distance(*i) <= nearest + 0.5).min_by(|a, b| side(*a).total_cmp(&side(*b)));
        let (line, x) = match (line, own_line) {
            (Some(line), _) => (line, x),
            // No line is there: the next line of the document, in the next column for example.
            (None, Some(at)) => {
                let next = if down { lines.iter().copied().find(|i| *i > at) } else { lines.iter().copied().rev().find(|i| *i < at) };
                let next = next?;
                (next, x - plane(at).x + plane(next).x)
            }
            (None, None) => return None,
        };
        self.line_pos(dom, host, line, x).map(|p| self.canon(dom, host, p))
    }

    /// The first boundary point of the line of `pos` in logical order, or the last one (`end`).
    pub(crate) fn line_edge(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos, end: bool, root: NodeId) -> Option<Pos> {
        let place = self.place(dom, host, pos)?;
        let line = self.line_of(dom, &place, root)?;
        let ends: Vec<(Pos, Pos)> = self.lines[line].leaves.iter().filter_map(|l| self.leaf_ends(dom, l)).collect();
        let found = if end {
            ends.iter().map(|e| e.1).max_by(|a, b| compare(dom, *a, *b))
        } else {
            ends.iter().map(|e| e.0).min_by(|a, b| compare(dom, *a, *b))
        }?;
        Some(self.canon(dom, host, found))
    }

    /// The rectangles of the leaves of a range in the viewport, and for each text leaf its key and the part of
    /// its text in the range: `(key, rectangle, start, end)` with offsets of the text of the fragment.
    pub(crate) fn range_parts(&self, dom: &Dom, host: &mut dyn TextHost, start: Pos, end: Pos) -> Vec<Part> {
        let mut out = Vec::new();
        if compare(dom, start, end) != Ordering::Less {
            return out;
        }
        for line in &self.lines {
            for leaf in &line.leaves {
                let Some((a, b)) = self.leaf_ends(dom, leaf) else { continue };
                // The leaf is in the range if it starts before the end of the range and ends after its start.
                if compare(dom, a, end) != Ordering::Less || compare(dom, b, start) != Ordering::Greater {
                    continue;
                }
                match &leaf.kind {
                    LeafKind::Text(t) => {
                        let from = if start.node == t.node { start.offset.max(t.src.0) } else { t.src.0 };
                        let to = if end.node == t.node { end.offset.min(t.src.1) } else { t.src.1 };
                        let (da, db) = (t.to_display(dom, from), t.to_display(dom, to));
                        if da >= db {
                            continue;
                        }
                        let width = line.mode.plane_in(leaf.rect).width;
                        let (xa, xb) = (t.x_of(host, da, width), t.x_of(host, db, width));
                        out.push(Part { node: t.node, src: t.src, text: Some((da, db)), x: (xa, xb) });
                    }
                    LeafKind::Atom(n) => out.push(Part { node: *n, src: (0, 0), text: None, x: (0.0, line.mode.plane_in(leaf.rect).width) }),
                }
            }
        }
        out
    }

    /// The rectangles of a part of a text node in the viewport, one for each fragment. `part` has byte offsets of
    /// the text. A part without characters has one rectangle without a width.
    pub(crate) fn text_parts(&self, dom: &Dom, host: &mut dyn TextHost, n: NodeId, part: (usize, usize)) -> Vec<Rect> {
        let empty = part.0 == part.1;
        let mut out = Vec::new();
        for at in self.leaves_of(n) {
            let Some(t) = self.text_leaf(at) else { continue };
            let (from, to) = (part.0.max(t.src.0), part.1.min(t.src.1));
            if from > to || (from == to && !empty) {
                continue;
            }
            let (da, db) = (t.to_display(dom, from), t.to_display(dom, to));
            if da == db && !empty {
                // White space that collapsed.
                continue;
            }
            let mode = self.lines[at.0].mode;
            let r = mode.plane_in(self.leaf(at).rect);
            let (a, b) = (t.x_of(host, da, r.width), t.x_of(host, db, r.width));
            if empty {
                // The place at a soft line break is on the later line.
                out.clear();
            }
            out.push(mode.plane_out(Rect::new(r.x + a.min(b), r.y, (b - a).abs(), r.height)));
        }
        out
    }

    /// The number of lines, text nodes, and boxes: the work to build the map is in proportion to it.
    pub(crate) fn size(&self) -> usize {
        self.lines.len() + self.by_node.len() + self.boxes.len()
    }

    /// Gives each fragment of a part of a text node to `add`, with the part of the fragment. `part` has byte offsets of the
    /// text. Each byte of the text of a fragment is a step of `work`.
    pub(crate) fn covered(&self, dom: &Dom, host: &mut dyn TextHost, n: NodeId, part: (usize, usize), work: &mut usize, add: &mut dyn FnMut(Covered, &mut usize)) {
        for at in self.by_node.get(&n).into_iter().flatten() {
            if *work == 0 {
                return;
            }
            *work -= 1;
            let Some(t) = self.text_leaf(*at) else { continue };
            let (from, to) = (part.0.max(t.src.0), part.1.min(t.src.1));
            if from >= to {
                continue;
            }
            *work = work.saturating_sub(16 + t.text.len());
            let (da, db) = (t.to_display(dom, from), t.to_display(dom, to));
            if da >= db {
                continue;
            }
            let mode = self.lines[at.0].mode;
            let r = mode.plane_in(self.leaf(*at).rect);
            let x = (t.x_of(host, da, r.width), t.x_of(host, db, r.width));
            let rect = mode.plane_out(Rect::new(r.x + x.0.min(x.1), r.y, (x.1 - x.0).abs(), r.height));
            add(Covered { key: (t.node, t.src.0 as u32, t.src.1 as u32), x, rect }, work);
        }
    }

    /// The key of the fragment of a text leaf for the paint.
    pub(crate) fn leaf_key(&self, at: (usize, usize)) -> Option<((NodeId, u32, u32), Rect)> {
        let t = self.text_leaf(at)?;
        Some(((t.node, t.src.0 as u32, t.src.1 as u32), self.leaf(at).rect))
    }

    /// The advance of the character after the caret, for `caret-shape`. It is negative in text from right to left. The
    /// caret after the last character has the width of a space.
    pub(crate) fn caret_advance(&self, dom: &Dom, host: &mut dyn TextHost, pos: Pos, place: &Place) -> f32 {
        let Some((at, t)) = place.leaf.and_then(|at| Some((at, self.text_leaf(at)?))) else {
            let style = place.boxed.and_then(|n| dom.style(n));
            return style.map_or(1.0, |s| {
                let font = crate::font::font_of(host, s);
                host.measure(font, s.font_size, " ")
            });
        };
        let here = if t.node == pos.node { t.to_display(dom, pos.offset) } else { t.text.len() };
        let next = edit::next_boundary(&t.text, here);
        if next > here {
            let r = self.lines[at.0].mode.plane_in(self.leaf(at).rect);
            return t.x_of(host, next, r.width) - t.x_of(host, here, r.width);
        }
        let space = host.measure(t.font, t.size, " ");
        if t.rtl { -space } else { space }
    }

    /// The border box of the first fragment of an element in the viewport.
    pub(crate) fn box_rect(&self, n: NodeId) -> Option<Rect> {
        self.boxes.get(&n).map(|i| i.first)
    }
}

/// One leaf of a range.
pub(crate) struct Part {
    /// The text node of a text fragment, or the element of a piece.
    pub node: NodeId,
    pub src: (usize, usize),
    /// The part of the text of the fragment that is in the range. `None` for a piece.
    pub text: Option<(usize, usize)>,
    /// The distances from the start side of the fragment to the start and to the end of the part: from the
    /// left end, from the top end in a vertical line, and from the bottom end in a line of `sideways-lr`.
    pub x: (f32, f32),
}
