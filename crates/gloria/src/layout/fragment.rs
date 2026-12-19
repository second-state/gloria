//! The fragment tree: the result of layout.

use crate::dom::{Dom, DomTree, NodeId};
use crate::geom::{Edges, Point, Rect};
use crate::host::FontId;
use crate::matrix::Matrix4;
use crate::paint::ImageId;
use crate::style::{Bullet, ComputedStyle, Contain, Overflow};
use std::fmt::Write;
use std::rc::Rc;

/// One fragment. `rect` is the border box. Its position is relative to the border box of the parent fragment.
// `non_exhaustive` stops only the code of other crates. The private field stops the other modules of this crate too.
#[allow(clippy::manual_non_exhaustive)]
#[derive(Debug)]
pub struct Fragment {
    pub rect: Rect,
    pub kind: FragKind,
    pub children: Vec<Fragment>,
    /// Only `Fragment::new` makes a fragment: it counts the bytes of the fragment (`super::meter`).
    _counted: (),
}

impl Clone for Fragment {
    /// Copy the descendants with a list of work, not with recursion. Layout copies a result that it kept when
    /// the stack is almost full, and that result can have more levels than the free stack has room for.
    fn clone(&self) -> Fragment {
        let start = |f: &Fragment| Fragment::new(f.rect, f.kind.clone(), Vec::with_capacity(f.children.len()));
        // The fragments on the way from `self` to the fragment in work: the source, the copy, and the number
        // of children that the copy has.
        let mut path = vec![(self, start(self))];
        loop {
            let (source, copy) = path.last_mut().expect("the path has the fragment in work");
            if let Some(child) = source.children.get(copy.children.len()) {
                let next = (child, start(child));
                path.push(next);
                continue;
            }
            let (_, done) = path.pop().expect("the path has the fragment in work");
            match path.last_mut() {
                Some((_, parent)) => parent.children.push(done),
                None => return done,
            }
        }
    }
}

impl Drop for Fragment {
    /// Free the descendants with a list of work, not with recursion: a later task can free a deep tree when
    /// the stack is almost full.
    fn drop(&mut self) {
        super::meter::sub(self.own_bytes());
        let mut work = std::mem::take(&mut self.children);
        while let Some(mut f) = work.pop() {
            work.append(&mut f.children);
        }
    }
}

#[derive(Clone, Debug)]
pub enum FragKind {
    Box(Box<BoxFrag>),
    /// A line box. Its children are the inline content of one line.
    Line,
    Text(Box<TextFrag>),
}

/// What a box fragment shows in its content box, apart from its children.
#[derive(Clone, Debug, PartialEq)]
pub enum BoxContent {
    None,
    /// An image, and its pixel density: the number of image pixels for each CSS pixel.
    Image(ImageId, f32),
    /// The drawing of the `svg` element of the box.
    Svg,
    /// The bitmap of the `canvas` element of the box.
    Canvas,
    /// The icon of an image that did not load.
    BrokenIcon,
    /// A check box (`radio` false) or a radio button (`radio` true).
    Check { radio: bool, checked: bool },
    /// The arrow of a `select`.
    SelectArrow,
    /// A bullet of a list item.
    Bullet(Bullet),
    /// A `fieldset` with a rendered legend. `BoxFrag::border` has the space of the legend at the block start. The
    /// rectangle is the border box of the legend without its relative offset, relative to the fragment.
    Fieldset(Rect),
    /// The paint of the box of a `fieldset` (`paint::build`): no border shows behind the rectangle.
    BorderGap(Rect),
    /// The gaps of a container whose rules show (`layout::gaps`).
    Gaps(std::rc::Rc<super::gaps::Gaps>),
    /// A table with captions or with collapsed borders.
    Table(Box<super::table::TableBox>),
    /// A box whose border shows as a part of the collapsed borders of its table.
    Bare,
}

/// The place of a fragment of an inline box in the full box, for a box with a background image or a border image
/// and with more than one fragment. The image is the image of the box on one line, cut into the fragments
/// (`box-decoration-break: slice`, CSS Fragmentation 3, section 5.4.1).
#[derive(Clone, Debug)]
pub struct Slice {
    /// The widths of the fragments before and after this one, at the two sides of the line.
    pub outside: Edges,
    /// The border and the padding of the full box.
    pub border: Edges,
    pub padding: Edges,
}

/// The tracks of a grid on one axis after the layout, with the implicit tracks.
#[derive(Clone, Debug, PartialEq)]
pub struct GridTracks {
    /// The tracks are the ones of the grid around this one.
    pub subgrid: bool,
    pub sizes: Vec<f32>,
    /// The names of each line: one list more than the tracks.
    pub names: Vec<Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct BoxFrag {
    pub style: Rc<ComputedStyle>,
    pub node: Option<NodeId>,
    pub border: Edges,
    pub padding: Edges,
    /// The used margins. An `auto` margin has the space that it takes. A script reads them (`getComputedStyle`).
    pub margin: Edges,
    /// The used values of `top`, `right`, `bottom`, and `left` of a positioned box, for `getComputedStyle`. NaN is
    /// `auto`, which stays for a sticky box.
    pub inset: Edges,
    pub content: BoxContent,
    /// True for a fragment of an inline box.
    pub inline: bool,
    /// The distance from the top border edge to the first baseline, if the box has one.
    pub first_baseline: Option<f32>,
    /// The last baseline that a line uses for `baseline-source: auto`. For a table, a flex container, and a grid it is the first one.
    pub last_baseline: Option<f32>,
    /// For a table, a flex container, and a grid: the last baseline, for `baseline-source: last`.
    pub end_baseline: Option<f32>,
    /// For a scroll container: the size of its content in the inline axis and in the block axis from the start of the
    /// content box, with the margin at the end. The box can be smaller. Zero: the children give the size.
    pub flow_end: (f32, f32),
    /// For a grid: its columns and its rows, for `getComputedStyle`.
    pub tracks: Option<Rc<[GridTracks; 2]>>,
    /// The scrollable overflow rectangle, relative to the border box of this fragment. For a scroll container it is the
    /// padding box with the content and with the padding at the end of the content.
    pub overflow: Rect,
    /// The offset of a box with `position: sticky`, or of a box with an anchor, for the current scroll offsets.
    /// `layout::sticky::update` sets it.
    pub sticky: super::anchor::Moves,
    /// The writing mode of the content of the box. `None` is `horizontal-tb`, and it is the value during the
    /// layout: `super::flip` sets the mode when the fragment goes into the physical space.
    pub flow: Option<crate::writing::Mode>,
    /// The place of the box in the order-modified document order (`tree::number`). The paint gives the positioned
    /// boxes with the same `z-index` this order: layout puts an absolutely positioned box after the other children
    /// of its containing block.
    pub order: u32,
    /// The place in the full box, if the box goes over more than one line and has a background image.
    pub slice: Option<Box<Slice>>,
    /// A short name for the layout tree dump: `flex`, `table`, `cell`, and so on.
    pub role: &'static str,
    /// The facts that the build of a display list read for the box (`paint::build::Facts`).
    pub(crate) paint: PaintMemo,
}

/// The facts that one build of a display list read for a box, with the number of that build. Each paint phase walks
/// the boxes again, and the walks of one build read the facts one time. A copy of a fragment has no facts.
#[derive(Default)]
pub(crate) struct PaintMemo(pub(crate) std::cell::Cell<Option<(u64, crate::paint::build::Facts)>>);

impl Clone for PaintMemo {
    fn clone(&self) -> PaintMemo {
        PaintMemo::default()
    }
}

impl std::fmt::Debug for PaintMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("PaintMemo")
    }
}

impl BoxFrag {
    /// True for a row, a row group, a column, or a column group of a table.
    pub fn is_part(&self) -> bool {
        matches!(self.role, "row" | "row-group" | "column" | "column-group")
    }

    /// The boxes that the motion path reads.
    pub(crate) fn around(&self) -> Option<&crate::shape::Boxes> {
        self.sticky.around.as_deref()
    }

    /// The widths of the borders without the space of the scroll bars (`ComputedStyle::bars`).
    pub(crate) fn own_border(&self) -> Edges {
        let (b, bars) = (&self.border, &self.style.bars);
        if bars.is_zero() {
            return *b;
        }
        let less = |a: f32, b: f32| (a - b).max(0.0);
        Edges::new(less(b.top, bars.top), less(b.right, bars.right), less(b.bottom, bars.bottom), less(b.left, bars.left))
    }
}

#[derive(Clone, Debug)]
pub struct TextFrag {
    pub text: String,
    pub style: Rc<ComputedStyle>,
    pub node: Option<NodeId>,
    pub font: FontId,
    /// The distance from the top of the fragment to the baseline.
    pub ascent: f32,
    /// Space added after each space character, on top of `word-spacing` (for `text-align: justify`).
    pub justify: f32,
    /// Space added after each character (`text-justify`).
    pub spread: f32,
    /// The text goes from right to left: its level in the Unicode Bidirectional Algorithm is odd. The text is in
    /// logical order.
    pub rtl: bool,
    /// How the text goes: horizontal, or one of the forms of vertical text. For vertical text, the width of
    /// the fragment in the logical space of the layout is its height on the screen, and `ascent` is the
    /// distance from the side of the ascenders of sideways text to the baseline.
    pub flow: crate::writing::TextFlow,
    /// The byte range of the text in the text of the node. The text of the fragment can be shorter than the
    /// range (white space collapsed), and `text-transform` can change its length.
    pub src: (u32, u32),
    /// The insets of the decorations of the style at the two ends of the fragment, in the order of the list: the left end
    /// or the top end is first (`text-decoration-inset`).
    pub insets: Option<std::rc::Rc<[[f32; 2]]>>,
}

impl Fragment {
    /// Makes a fragment, and counts its bytes in the layout pass that runs (`super::meter`).
    pub fn new(rect: Rect, kind: FragKind, children: Vec<Fragment>) -> Fragment {
        let f = Fragment { rect, kind, children, _counted: () };
        super::meter::add(f.own_bytes());
        f
    }

    pub fn new_box(rect: Rect, frag: BoxFrag) -> Fragment {
        Fragment::new(rect, FragKind::Box(Box::new(frag)), Vec::new())
    }

    /// The bytes of the fragment without its children: its place in the list of its parent, and its data.
    fn own_bytes(&self) -> usize {
        use super::meter::BLOCK;
        std::mem::size_of::<Fragment>()
            + match &self.kind {
                FragKind::Box(b) => {
                    let slice = b.slice.as_ref().map_or(0, |_| std::mem::size_of::<Slice>() + BLOCK);
                    let gaps = match &b.content {
                        BoxContent::Gaps(gaps) => gaps.bytes(),
                        BoxContent::Table(table) => table.bytes() + BLOCK,
                        _ => 0,
                    };
                    std::mem::size_of::<BoxFrag>() + BLOCK + slice + gaps + b.sticky.bytes()
                }
                FragKind::Line => 0,
                FragKind::Text(t) => std::mem::size_of::<TextFrag>() + 2 * BLOCK + t.text.capacity(),
            }
    }

    /// Gives a box fragment the data of its anchor.
    pub(super) fn set_anchor(&mut self, data: super::anchor::AnchorFrag) {
        super::meter::sub(self.own_bytes());
        if let Some(b) = self.as_box_mut() {
            b.sticky.anchor = Some(Box::new(data));
        }
        super::meter::add(self.own_bytes());
    }

    /// Gives the fragment of a table its captions and its collapsed borders.
    pub(super) fn set_table(&mut self, data: super::table::TableBox) {
        super::meter::sub(self.own_bytes());
        if let Some(b) = self.as_box_mut() {
            b.content = BoxContent::Table(Box::new(data));
        }
        super::meter::add(self.own_bytes());
    }

    /// Gives a box with a motion path the boxes of its containing block.
    fn set_around(&mut self, cb: Option<(&BoxFrag, Rect)>) {
        super::meter::sub(self.own_bytes());
        if let Some(b) = self.as_box_mut() {
            b.sticky.around = cb.map(|(of, rect)| Box::new(crate::paint::build::shape_boxes(of, rect)));
        }
        super::meter::add(self.own_bytes());
    }

    /// The bytes of the fragment and of its descendants, as the meter counts them.
    pub(crate) fn tree_bytes(&self) -> usize {
        let (mut n, mut work) = (0, vec![self]);
        while let Some(f) = work.pop() {
            n += f.own_bytes();
            work.extend(&f.children);
        }
        n
    }

    /// The number of fragments in the tree.
    pub(super) fn count(&self) -> usize {
        let (mut n, mut work) = (0, vec![self]);
        while let Some(f) = work.pop() {
            n += 1;
            work.extend(&f.children);
        }
        n
    }

    /// The position of the fragment in the border box of its parent, with the offset of `position: sticky`.
    pub fn origin(&self) -> Point {
        match &self.kind {
            FragKind::Box(b) => {
                let s = b.sticky.get();
                Point::new(self.rect.x + s.x, self.rect.y + s.y)
            }
            _ => Point::new(self.rect.x, self.rect.y),
        }
    }

    /// The writing mode of the content of a box fragment.
    pub fn flow(&self) -> crate::writing::Mode {
        self.as_box().and_then(|b| b.flow).unwrap_or_default()
    }

    pub fn as_box(&self) -> Option<&BoxFrag> {
        match &self.kind {
            FragKind::Box(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_box_mut(&mut self) -> Option<&mut BoxFrag> {
        match &mut self.kind {
            FragKind::Box(b) => Some(b),
            _ => None,
        }
    }

    /// The scrollable overflow of this fragment, relative to its own border box.
    pub fn overflow(&self) -> Rect {
        match &self.kind {
            FragKind::Box(b) => b.overflow,
            _ => Rect::new(0.0, 0.0, self.rect.width, self.rect.height),
        }
    }

    /// The padding box, relative to the border box.
    pub fn padding_box(&self) -> Rect {
        let own = Rect::new(0.0, 0.0, self.rect.width, self.rect.height);
        match &self.kind {
            FragKind::Box(b) => own.inset(&b.border),
            _ => own,
        }
    }

    /// Computes the scrollable overflow of each box fragment below this fragment.
    pub fn compute_overflow(&mut self) -> Rect {
        self.overflow_in(None, None, false)
    }

    /// The area of the content in the flow of a scroll container: the margin boxes of its children with the padding of the
    /// container around them (CSS Overflow 3, section 2.2). The end of the content has its padding when the user
    /// scrolls to it. The content that overflows a child has no such padding.
    fn flow_area(&self) -> Option<Rect> {
        let b = self.as_box().filter(|b| (b.style.scrolls() || b.role == "viewport") && !b.inline)?;
        let margin_box = |c: &Fragment| {
            let Some(b) = c.as_box() else { return c.rect };
            let (m, i) = (&b.margin, &b.inset);
            // The place without the offset of `position: relative`.
            let moved = b.style.position == crate::style::Position::Relative;
            let (dx, dy) = if moved && !i.left.is_nan() && !i.top.is_nan() { (i.left, i.top) } else { (0.0, 0.0) };
            let r = &c.rect;
            Rect::new(r.x - dx - m.left, r.y - dy - m.top, (r.width + m.left + m.right).max(0.0), (r.height + m.top + m.bottom).max(0.0))
        };
        let in_flow = |c: &&Fragment| c.as_box().is_none_or(|b| !b.style.is_out_of_flow() && b.role != "marker");
        let mut all: Option<Rect> = None;
        let mut add = |r: Rect| all = Some(all.map_or(r, |a| a.union(&r)));
        for c in self.children.iter().filter(in_flow) {
            match &c.kind {
                // The rectangle of a line can be wider than its content.
                FragKind::Line => c.children.iter().filter(in_flow).for_each(|i| add(margin_box(i).translate(c.rect.x, c.rect.y))),
                _ => add(margin_box(c)),
            }
        }
        let (pad, border) = (&b.padding, &b.border);
        let (w, h) = (self.rect.width, self.rect.height);
        // Only the end sides scroll, and the padding at the start is in the padding box.
        let (left, top) = crate::paint::build::overflow_sides(self);
        let (inline, block) = b.flow_end;
        let (x, y) = if self.flow() == crate::writing::Mode::Htb { (inline, block) } else { (block, inline) };
        if all.is_none() && x == 0.0 && y == 0.0 {
            return None;
        }
        let mut r = all.unwrap_or_default();
        if x > 0.0 {
            (r.x, r.width) = (if left { w - border.right - pad.right - x } else { border.left + pad.left }, x);
        }
        if y > 0.0 {
            (r.y, r.height) = (if top { h - border.bottom - pad.bottom - y } else { border.top + pad.top }, y);
        }
        let (x0, x1) = if left { (r.x - pad.left, w - border.right) } else { (border.left, r.right() + pad.right) };
        let (y0, y1) = if top { (r.y - pad.top, h - border.bottom) } else { (border.top, r.bottom() + pad.bottom) };
        Some(Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)))
    }

    /// `compute_overflow` in a space: the style and the border box of the nearest box around this fragment that
    /// makes a space for its children (`ComputedStyle::makes_space`). The rectangle is relative to this fragment.
    /// `cb` is the containing block of this fragment, if it is not a root, and its border box.
    /// `flow`: the fragment is an anonymous box or a line of a scroll container.
    fn overflow_in(&mut self, space: Option<(&ComputedStyle, Rect)>, cb: Option<(&BoxFrag, Rect)>, flow: bool) -> Rect {
        if crate::guard::stack_low() {
            return self.overflow();
        }
        let own = Rect::new(0.0, 0.0, self.rect.width, self.rect.height);
        // The space of the scroll bars is not a part of the content.
        let mut all = match self.as_box().filter(|b| b.style.scrolls() && !b.inline) {
            Some(b) => own.inset(&b.border),
            None => own,
        };
        let style = self.as_box().filter(|b| !b.inline && b.style.makes_space()).map(|b| b.style.clone());
        let space = style.as_deref().map(|s| (s, own)).or(space);
        // A box without an area has no scrollable overflow, as in Chrome (`flow_area` counts the boxes in the flow).
        let flow = flow || self.as_box().is_some_and(|b| b.style.scrolls());
        let area = |r: &Rect| r.width > 0.0 && r.height > 0.0;
        // An inline box, a table row, and a table row group are not containing blocks.
        let cb = match &self.kind {
            FragKind::Box(b) if !b.inline && !b.is_part() => Some((&**b, own)),
            _ => cb,
        };
        let line = matches!(self.kind, FragKind::Line);
        for c in &mut self.children {
            let inner = flow && c.as_box().is_none_or(|b| b.node.is_none());
            let (x, y) = (-c.rect.x, -c.rect.y);
            let cb = cb.map(|(b, r)| (b, r.translate(x, y)));
            if c.as_box().is_some_and(|b| b.style.moves_around()) {
                c.set_around(cb);
            }
            let o = c.overflow_in(space.map(|(s, r)| (s, r.translate(x, y))), cb, inner);
            // The margins of an inline-level box are in its line.
            if let Some(b) = c.as_box().filter(|b| line && !b.inline && b.node.is_some() && !b.style.is_out_of_flow()) {
                let m = &b.margin;
                all = all.union(&Rect::new(c.rect.x - m.left, c.rect.y - m.top, (c.rect.width + m.left + m.right).max(0.0), (c.rect.height + m.top + m.bottom).max(0.0)));
            }
            if area(&o) {
                if let Some(o) = transformed(c, o.translate(c.rect.x, c.rect.y), space) {
                    all = if flow || area(&all) { all.union(&o) } else { o };
                }
            }
        }
        if let Some(end) = self.flow_area() {
            all = all.union(&end);
        }
        if flow && !area(&all) && self.as_box().is_some_and(|b| b.node.is_some()) {
            all = own;
        }
        if let FragKind::Box(b) = &mut self.kind {
            b.overflow = all;
            // The content that the box clips, and the content of a box with containment, is not in the scrollable
            // overflow of the boxes around it.
            if b.style.scrolls() || b.style.containment(b.inline).has(Contain::LAYOUT | Contain::PAINT) {
                return own;
            }
            let (x, y) = b.style.used_overflow();
            if x == Overflow::Clip {
                (all.x, all.width) = (own.x, own.width);
            }
            if y == Overflow::Clip {
                (all.y, all.height) = (own.y, own.height);
            }
        }
        all
    }
}

/// The bounds of `r` after the transform of the box `f`. `r` and the rectangle of `f` have the same origin.
/// The scrollable overflow of a box has the place that paint gives to its children (CSS Overflow 3, section 2.2).
/// `space` is the nearest box around `f` that makes a space. `None`: `f` is a plane of the 3D rendering context of
/// that box, which counts the bounds of its planes.
fn transformed(f: &Fragment, r: Rect, space: Option<(&ComputedStyle, Rect)>) -> Option<Rect> {
    use crate::paint::build::{bounds, transform_matrix};
    let Some(b) = f.as_box().filter(|b| !b.inline) else { return Some(r) };
    let parent = space.filter(|_| b.style.in_space);
    if parent.is_none() && !b.style.has_3d_transform() && !b.style.preserves_3d() {
        return Some(if b.style.has_transform() { bounds(&transform_matrix(&b.style, &f.rect, b.around()), r) } else { r });
    }
    if parent.is_some_and(|(s, _)| s.preserves_3d()) {
        return None;
    }
    let m = plane_matrix(b, &f.rect, parent);
    let mut all = m.homography().bounds(&r);
    if b.style.preserves_3d() {
        planes(f, &m, Point::default(), &mut all);
    }
    Some(all)
}

/// The matrix of a box at `rect` with the perspective of its parent.
fn plane_matrix(b: &BoxFrag, rect: &Rect, parent: Option<(&ComputedStyle, Rect)>) -> Matrix4 {
    use crate::paint::build::{perspective_matrix, transform_matrix_3d};
    let own = transform_matrix_3d(&b.style, rect, b.around());
    parent.map_or(own, |(s, r)| perspective_matrix(s, &r).mul(&own))
}

/// Adds the bounds of the planes in the 3D rendering context of `f`. `m` is the matrix of `f`, and `off` is the
/// origin of its parent.
fn planes(f: &Fragment, m: &Matrix4, off: Point, all: &mut Rect) {
    let Some(b) = f.as_box() else { return };
    let rect = f.rect.translate(off.x, off.y);
    fn walk(parent: (&ComputedStyle, Rect), f: &Fragment, m: &Matrix4, off: Point, all: &mut Rect) {
        if crate::guard::stack_low() {
            return;
        }
        for c in &f.children {
            match c.as_box() {
                Some(b) if b.style.in_space && !b.inline => {
                    let own = m.mul(&plane_matrix(b, &c.rect.translate(off.x, off.y), Some(parent)));
                    let o = b.overflow.translate(off.x + c.rect.x, off.y + c.rect.y);
                    *all = all.union(&own.homography().bounds(&o));
                    if b.style.preserves_3d() {
                        planes(c, &own, off, all);
                    }
                }
                // A child of the box can be in a line or in an anonymous box.
                Some(b) if b.node.is_some() => {}
                _ => walk(parent, c, m, Point::new(off.x + c.rect.x, off.y + c.rect.y), all),
            }
        }
    }
    walk((&b.style, rect), f, m, Point::new(rect.x, rect.y), all);
}

fn num(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// Prints the fragment tree as text. Each line has the kind, the name, and the border box in page coordinates.
pub fn dump(root: &Fragment, dom: &Dom) -> String {
    let mut out = String::new();
    dump_into(root, dom, 0.0, 0.0, 0, &mut out);
    out
}

fn dump_into(f: &Fragment, dom: &Dom, ox: f32, oy: f32, depth: usize, out: &mut String) {
    if crate::guard::stack_low() {
        return;
    }
    // The empty fragment of a forced line break is not in the dump.
    if matches!(&f.kind, FragKind::Text(t) if t.text.is_empty()) {
        return;
    }
    let x = ox + f.rect.x;
    let y = oy + f.rect.y;
    for _ in 0..depth {
        out.push_str("  ");
    }
    let pos = format!("{},{} {}x{}", num(x), num(y), num(f.rect.width), num(f.rect.height));
    match &f.kind {
        FragKind::Box(b) => {
            let name = match b.node {
                Some(n) => {
                    let mut s = dom.local_name(n).map(|l| l.to_string()).unwrap_or_default();
                    if let Some(id) = dom.attr(n, "id") {
                        s.push('#');
                        s.push_str(id);
                    }
                    s
                }
                None => "anon".to_string(),
            };
            let _ = writeln!(out, "{} <{}> {}", b.role, name, pos);
        }
        FragKind::Line => {
            let _ = writeln!(out, "line {pos}");
        }
        FragKind::Text(t) => {
            let _ = writeln!(out, "text {:?} {}", t.text, pos);
        }
    }
    for c in &f.children {
        dump_into(c, dom, x, y, depth + 1, out);
    }
}

#[cfg(test)]
mod clone_tests {
    use super::*;

    /// A copy of a tree with 200 000 levels needs no stack for each level, and it keeps the order of the children.
    #[test]
    fn a_copy_of_a_deep_tree_does_not_recurse() {
        let run = || {
            let leaf = |x: f32| Fragment::new(Rect { x, y: 0.0, width: 1.0, height: 1.0 }, FragKind::Line, Vec::new());
            let mut tree = leaf(0.0);
            for level in 1..200_000 {
                tree = Fragment::new(tree.rect, FragKind::Line, vec![leaf(level as f32), tree, leaf(-1.0)]);
            }
            let copy = tree.clone();
            let (mut f, mut levels) = (&copy, 1);
            while f.children.len() == 3 {
                assert_eq!((f.children[0].rect.x, f.children[2].rect.x), ((200_000 - levels) as f32, -1.0));
                f = &f.children[1];
                levels += 1;
            }
            (levels, f.children.len())
        };
        let result = std::thread::Builder::new().stack_size(64 << 10).spawn(run).expect("a thread").join().expect("the copy ends");
        assert_eq!(result, (200_000, 0));
    }
}
