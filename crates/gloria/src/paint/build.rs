//! Builds the display list from the fragment tree, in the paint order of CSS 2.2 appendix E.

use crate::css::color::Interpolation;
use super::edge::{Edge, Polygon};
use super::text_clip::Contours;
use super::{decoration, BlendMode, BorderStyle, DisplayItem, DisplayList, Filter, GradientShape, TextFlow};
use crate::css::values::{CssColor, LP};
use crate::dom::{Dom, DomTree, NodeId, Pseudo};
use crate::highlight::Segment;
use crate::geom::{Color, Edges, Point, Radii, Rect, Size as GSize};
use crate::layout::fragment::{BoxContent, BoxFrag, FragKind, Fragment, TextFrag};
use crate::layout::tree::ImageInfo;
use crate::matrix::Matrix4;
use super::space::Plane;
use crate::shape::{Boxes, Outline, Shape};
use crate::style::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

mod controls;
mod gaps;
mod reflect;
pub(crate) mod parts;

/// A function from the id, the element of the box, the size of the box, and the zoom to a filter.
type FindFilter<'a> = dyn Fn(&str, Option<NodeId>, [f32; 2], f32) -> Option<Rc<crate::svg::SvgFilter>> + 'a;

/// A function from the id, the name, and the element of the box to an SVG element.
type FindCover<'a> = dyn Fn(&str, &str, Option<NodeId>) -> Option<NodeId> + 'a;

/// What the builder needs from the page.
pub struct PaintInput<'a> {
    pub dom: &'a Dom,
    /// The decoded image for the absolute URL of a background image.
    pub background: &'a dyn Fn(&str) -> Option<ImageInfo>,
    /// The size of a decoded image in pixels. For an SVG file it is the natural size in CSS pixels.
    pub image_size: &'a dyn Fn(super::ImageId) -> Option<(u32, u32)>,
    /// The drawing of an SVG document for a box of this width and height in CSS pixels: the image and its size
    /// in pixels. The outer `None`: the source is not an SVG document. The inner `None`: the drawing does not show.
    pub svg: &'a dyn Fn(crate::svg::inline::Source, f32, f32) -> crate::svg::inline::Drawing,
    /// The SVG `filter` element with an id, for a box with this size and zoom. `None`: there is no such element.
    pub filter: &'a FindFilter<'a>,
    /// The SVG element with this id and this name (`mask` or `clipPath`) in the tree of an element.
    pub cover: &'a FindCover<'a>,
    /// For a hit test: the elements that an `svg` element shows at a point of its content box, from the top, and the
    /// size of that box. `false`: only the first one.
    pub shape: &'a dyn Fn(NodeId, Point, GSize, bool) -> Vec<NodeId>,
    /// The image of the bitmap of a `canvas` element and its size in pixels. `None`: the canvas has no bitmap.
    pub canvas: &'a dyn Fn(NodeId) -> Option<(super::ImageId, u32, u32)>,
    /// The contours of a text item or of a line item, with at most this number of points (`text_clip::contours`).
    pub outline: &'a dyn Fn(&DisplayItem, &mut usize) -> Option<Contours>,
    /// The gaps of a text item for a decoration line between two distances from its baseline (`decoration::gaps`).
    pub ink: &'a dyn Fn(&DisplayItem, (f32, f32)) -> super::decoration::Gaps,
    /// The scroll offset of the viewport.
    pub scroll: Point,
    pub viewport: GSize,
    /// The visual viewport: the scroll bars of the document are at its edges.
    pub(crate) view: crate::visual::View,
    /// The display items of the text of the text controls, relative to the content box of each control.
    /// The builder paints them in place of the children of the box (see `crate::input::text`).
    pub controls: &'a HashMap<NodeId, Vec<DisplayItem>>,
    /// The ranges of the scroll offsets of the text controls.
    pub ranges: &'a HashMap<NodeId, ScrollRange>,
    /// The display lists of the child frames, by their `iframe` elements. The coordinates of a list are in the
    /// viewport of its frame, and the builder puts the list into the content box of the element.
    pub frames: &'a HashMap<NodeId, std::rc::Rc<DisplayList>>,
    /// True if the builder paints the scroll bars.
    pub scrollbars: bool,
    /// The selection of the document and its caret.
    pub selection: &'a SelectionPaint,
    /// The styles of the parts of the scroll bars.
    pub(crate) looks: &'a crate::bars::Looks,
    /// The text with the highlights of `CSS.highlights`.
    pub(crate) highlights: Option<&'a crate::highlight::Shown>,
    /// The matches of the text search, and the index of the active match.
    pub(crate) finds: Option<(&'a crate::find::Marks, Option<u32>)>,
}

/// What the builder paints for the selection of the document. The page calculates it from the selection and
/// the fragment tree (`crate::input::select`). The places are relative to a fragment, so the builder needs no
/// text measurement.
#[derive(Default)]
pub struct SelectionPaint {
    /// The text fragments with a selected part or with the caret. The key is the node and the byte range of
    /// the fragment in the text of the node (`TextFrag::src`).
    pub text: HashMap<(NodeId, u32, u32), TextMark>,
    /// The selected elements that are one piece (an image, for example): the color above the box.
    pub pieces: HashMap<NodeId, Color>,
    /// The caret in a box without text: the element, and the rectangle relative to its border box.
    pub caret: Option<(NodeId, Rect, Color, CaretShape)>,
}

/// The selected part of one text fragment, and the caret in it.
#[derive(Default)]
pub struct TextMark {
    /// The distances from the left end of the fragment to the two ends of the selected part, the color behind
    /// the text, and the color of the selected text if it is not the color of the text.
    pub range: Option<(f32, f32, Color, Option<Color>)>,
    /// The distance from the left end of the fragment to the caret, the advance of the character after it, the color, and
    /// the shape.
    pub caret: Option<(f32, f32, Color, CaretShape)>,
    /// The text of a composition of the input method: the distances from the left end of the fragment to the
    /// two ends of the line under the text, and the color of the line.
    pub underline: Option<(f32, f32, Color)>,
}

/// The clip of a box for its content: a rounded rectangle, and the polygon of a box with an `Edge`.
#[derive(Clone)]
struct BoxClip {
    rect: Rect,
    radii: Radii,
    polygon: Option<Rc<Polygon>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// The backgrounds and borders of block-level boxes in flow.
    Block,
    Float,
    /// Text, inline boxes, and atomic inlines.
    Inline,
}

/// A positioned box or a stacking context that its parent stacking context paints in z order.
struct Entry<'f> {
    frag: &'f Fragment,
    /// The page position of the origin of the parent fragment.
    off: Point,
    clips: Vec<BoxClip>,
    z: i32,
    /// The place in the order of the document among the boxes with the same `z`.
    order: u32,
    /// True if the box makes a stacking context.
    real: bool,
    /// The entry paints only the scroll bars and the resize handle of the box (`Builder::late_parts`).
    parts: bool,
}

struct Builder<'a> {
    input: &'a PaintInput<'a>,
    /// The elements of the pseudo-elements by the addresses of their styles, after the first use (`Builder::owner`).
    owners: Option<HashMap<*const ComputedStyle, NodeId>>,
    items: Vec<DisplayItem>,
    /// The state of a hit test. With it, the builder makes no items: it finds the last box that it paints at one point.
    hit: Option<HitState<'a>>,
    /// The color of the mask that `image_item` makes from an SVG file, while a `mask-image` paints.
    mask: Option<[u8; 4]>,
    /// The largest number of bytes of the items of this document (`build_within`).
    room: usize,
    /// The number of bytes of the first `seen` items, without the items of the child frames.
    bytes: usize,
    seen: usize,
    text: TextShapes,
    /// The space of the box that `context` paints next: its parent has a perspective or keeps its children in its
    /// 3D rendering context.
    space: Option<Box<Space>>,
    /// The planes of the 3D rendering context that paints now.
    planes: Option<Box<Planes>>,
    /// The scroll containers without a stacking context that have a positioned box in them: the stacking context
    /// paints their scroll bars after that box, because the box can cover the place of the bars.
    late_parts: Vec<*const Fragment>,
    /// The number of items of the boxes with a reflection.
    reflected: usize,
    /// The number of this build. A box keeps the facts of the last build that read them (`Builder::facts`).
    build: u64,
}

/// What the walks read from the style and from the node of a box. The builder walks the children of a box one time
/// for each paint phase, and one more time to find the stacking contexts: a box reads its facts one time in a build.
#[derive(Clone, Copy)]
pub(crate) struct Facts {
    /// True if the parent stacking context paints the box in z order: the box is positioned or makes a stacking context.
    separate: bool,
    /// True if the box makes a stacking context (`ComputedStyle::stacks`).
    stacks: bool,
    /// True if the box clips its content (`Builder::clip_of`).
    clips: bool,
    /// The scroll offset of the element.
    scroll: Point,
    /// True if the box is a text control with items of the page.
    control: bool,
}

struct Space {
    /// The matrix of the parent with its perspective.
    base: Matrix4,
    /// True if the box is a plane of `Builder::planes`.
    plane: bool,
}

/// The space that a box makes for its children.
struct ChildSpace {
    base: Matrix4,
    /// The plane of the box itself, if the box keeps its children in its 3D rendering context: its matrix, and
    /// true if `backface-visibility` hides it.
    own: Option<(Matrix4, bool)>,
}

#[derive(Default)]
struct Planes {
    list: Vec<Plane>,
    /// The point of a hit test, in the coordinates of the box that started the context.
    point: Option<Point>,
}

/// The text of the boxes with `background-clip: text`, and the work for it that is left for this list.
struct TextShapes {
    /// The contours of the text of a fragment. A fragment can be in more than one box with the clip. The builder
    /// does not read through the pointer.
    contours: HashMap<*const Fragment, Option<std::rc::Rc<Contours>>>,
    points: usize,
    fragments: usize,
    /// The text of the `fieldset` that paints now.
    fieldset: Option<Option<TextShape>>,
}

impl TextShapes {
    fn new() -> TextShapes {
        TextShapes { contours: HashMap::new(), points: 1 << 20, fragments: 1 << 20, fieldset: None }
    }
}

/// The text that clips the background of a box.
enum TextShape {
    Polygon(Vec<Point>),
    /// There are no outlines: the items of the text, which get one color.
    Items(Vec<DisplayItem>),
}

/// The result of a hit test: the identity of the fragment (the builder does not read through the pointer), and the
/// element of its drawing for an `svg` element.
pub(super) type Found = (*const Fragment, Option<NodeId>);

/// The state of a hit test. The builder walks the fragments in paint order, so the last fragment that
/// contains the point is the fragment that the user sees there.
struct HitState<'a> {
    /// The point in the coordinates of each open transform. `None` if a transform has no inverse.
    points: Vec<Option<Point>>,
    /// One entry for each open clip: true if the point is in the clip.
    clips: Vec<bool>,
    /// The number of open clips that do not contain the point.
    outside: usize,
    /// The last fragment at the point, or each one (`all`) in paint order.
    found: Vec<Found>,
    all: bool,
    /// The number of the fragments that the builder visited.
    visited: Cell<u64>,
    /// The viewport fragment, if the document can have inert elements: the search does not find them.
    root: Option<&'a Fragment>,
    inert: crate::toplayer::InertNodes,
    /// The nodes of the boxes around the fragments without a node, after the first such fragment at the point.
    owners: Option<HashMap<*const Fragment, NodeId>>,
    /// The search for a scroll bar or for a resize handle. `None`: the hit test does not look for them.
    parts: Option<parts::PartSearch>,
    /// The last polygon of a box clip at each depth of `clips`, with the point and the answer: each entry in a box has the
    /// clip of the box.
    last_clips: Vec<Option<(Rc<Polygon>, Point, bool)>>,
}

impl<'a> HitState<'a> {
    fn add_clip(&mut self, inside: bool) {
        self.clips.push(inside);
        self.outside += usize::from(!inside);
    }

    /// True if the polygon of a box clip contains the point.
    fn clip_has(&mut self, polygon: &Rc<Polygon>, p: Point) -> bool {
        let depth = self.clips.len();
        if self.last_clips.len() <= depth {
            self.last_clips.resize(depth + 1, None);
        }
        if let Some((_, _, inside)) = self.last_clips[depth].as_ref().filter(|(of, at, _)| Rc::ptr_eq(of, polygon) && *at == p) {
            return *inside;
        }
        let inside = self.polygon_has(polygon, p);
        self.last_clips[depth] = Some((polygon.clone(), p, inside));
        inside
    }

    /// The same for each polygon. Its points are work of the hit test.
    fn polygon_has(&self, (points, even_odd): &Polygon, p: Point) -> bool {
        self.visited.set(self.visited.get() + points.len() as u64 / 8);
        polygon_contains(points, *even_odd, p)
    }

    fn new(root: &'a Fragment, input: &PaintInput, x: f32, y: f32) -> HitState<'a> {
        let root = crate::toplayer::can_have_inert(input.dom).then_some(root);
        HitState { points: vec![Some(Point::new(x, y))], clips: Vec::new(), outside: 0, found: Vec::new(), all: false, visited: Cell::new(0), root, inert: Default::default(), owners: None, parts: None, last_clips: Vec::new() }
    }

    /// Records the results for what paints now.
    fn add_found(&mut self, found: impl Iterator<Item = Found>) {
        self.found.extend(found);
        if !self.all {
            self.found.drain(..self.found.len().saturating_sub(1));
        }
    }

    fn point(&self) -> Option<Point> {
        if self.outside > 0 {
            return None;
        }
        self.points.last().copied().flatten()
    }

    /// Takes the results of the hit test: the next boxes are in another plane.
    fn take_found(&mut self) -> (Vec<Found>, Option<parts::Parts>) {
        (std::mem::take(&mut self.found), self.parts.as_mut().and_then(|s| s.found.take()))
    }
}

/// Finds the fragment that is painted last at a point of the viewport. The result is the list of the fragments
/// from the viewport fragment to that fragment. It is empty if no fragment is at the point.
///
/// A box takes the point in its border box (with the border radii) if it has `visibility: visible` and
/// `pointer-events` is not `none`. A clip of `overflow` or of `clip-path` and a transform apply as in paint.
///
/// The node is the element of the drawing at the point, if the last fragment is an `svg` element.
pub fn hit_test<'f>(root: &'f Fragment, input: &'f PaintInput<'f>, x: f32, y: f32) -> (Vec<&'f Fragment>, Option<NodeId>) {
    let (path, shape, _) = hit_path(root, input, x, y);
    (path, shape)
}

/// `hit_test`, and the number of the fragments that the search visited.
pub(crate) fn hit_path<'f>(root: &'f Fragment, input: &'f PaintInput<'f>, x: f32, y: f32) -> (Vec<&'f Fragment>, Option<NodeId>, u64) {
    let state = run_hit(root, input, HitState::new(root, input, x, y));
    let visited = state.as_ref().map_or(0, |h| h.visited.get());
    let mut path = Vec::new();
    let Some(&(target, shape)) = state.as_ref().and_then(|h| h.found.last()) else { return (path, None, visited) };
    find_path(root, target, &mut path);
    (path, shape, visited)
}

/// The elements at a point of the viewport, from the one that is painted last, and the number of the fragments that
/// the search visited. An element is in the list one time for its boxes, and one time for each pseudo-element. A text
/// is not in the list, except a text in a `slot` element, which has no box: the result is the text node then.
///
/// The list is empty if the point is not in the viewport.
pub(crate) fn hit_list(root: &Fragment, input: &PaintInput, x: f32, y: f32) -> (Vec<NodeId>, u64) {
    let mut state = HitState::new(root, input, x, y);
    state.all = true;
    let Some(state) = run_hit(root, input, state) else { return Default::default() };
    let dom = input.dom;
    // The nodes of the fragments at the point, and true for a fragment with a node of its own. A backdrop has the node
    // of the next child of the viewport.
    let mut at: HashMap<*const Fragment, (Option<NodeId>, bool)> = state.found.iter().map(|f| (f.0, (None, false))).collect();
    let (owners, mut visited) = owners(root, dom);
    visited += state.visited.get();
    let mut stack = vec![root];
    while let Some(f) = stack.pop() {
        visited += 1;
        if let Some(entry) = at.get_mut(&(f as *const Fragment)) {
            // Text that a style makes has no element.
            let owner = || owners.get(&(f as *const Fragment)).copied().filter(|_| f.as_box().is_some());
            *entry = (node_of(f).or_else(owner), node_of(f).is_some());
        }
        stack.extend(&f.children);
    }
    for pair in root.children.windows(2) {
        if let Some(entry) = at.get_mut(&(&pair[0] as *const Fragment)).filter(|_| pair[0].as_box().is_some_and(|b| b.role == "backdrop")) {
            entry.0 = node_of(&pair[1]);
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (f, shape) in state.found.iter().rev() {
        let (node, own) = shape.map_or_else(|| at[f], |n| (Some(n), true));
        let Some(n) = node else { continue };
        let shows = dom.is_element(n) || dom.parent(n).is_some_and(|p| dom.is_html(p, "slot"));
        if shows && (!own || seen.insert(n)) {
            out.push(n);
        }
    }
    // The viewport has the point: the root element takes it also if its box does not.
    if !state.found.is_empty() {
        out.extend(dom.root_element());
    }
    (out, visited)
}

fn run_hit<'f>(root: &'f Fragment, input: &'f PaintInput<'f>, state: HitState<'f>) -> Option<HitState<'f>> {
    let mut b = Builder { input, owners: None, items: Vec::new(), hit: Some(state), mask: None, room: usize::MAX, bytes: 0, seen: 0, text: TextShapes::new(), space: None, planes: None, late_parts: Vec::new(), reflected: 0, build: next_build() };
    b.context(root, Point::default(), true);
    b.hit
}

fn node_of(f: &Fragment) -> Option<NodeId> {
    match &f.kind {
        FragKind::Box(b) => b.node,
        FragKind::Text(t) => t.node,
        FragKind::Line => None,
    }
}

impl HitState<'_> {
    /// True if the fragment is a part of an inert element (`crate::toplayer::is_inert`).
    fn is_inert(&mut self, dom: &Dom, f: &Fragment) -> bool {
        let Some(root) = self.root else { return false };
        if let Some(n) = node_of(f) {
            return self.inert.has(dom, n);
        }
        // The fragment has no node: the box of a pseudo-element or an anonymous box. A backdrop is not inert, because
        // its element is in the top layer, over the boxes that a modal dialog blocks.
        let owners = self.owners.get_or_insert_with(|| {
            let (owners, visited) = owners(root, dom);
            self.visited.set(self.visited.get() + visited);
            owners
        });
        let owner = owners.get(&(f as *const Fragment)).copied();
        owner.is_some_and(|n| self.inert.has(dom, n))
    }
}

/// The style of the box of a pseudo-element that has another containing block than its element: its fragment is not in
/// the fragment of the element.
fn placed_pseudo(f: &Fragment) -> Option<*const ComputedStyle> {
    let b = f.as_box().filter(|b| b.node.is_none() && matches!(b.style.position, Position::Absolute | Position::Fixed))?;
    matches!(b.style.content, Content::Items(_)).then_some(std::rc::Rc::as_ptr(&b.style))
}

/// The pseudo-elements with a box that can have the style of `placed_pseudo`.
fn generated(dom: &Dom, n: NodeId) -> impl Iterator<Item = *const ComputedStyle> + '_ {
    [crate::dom::Pseudo::Before, crate::dom::Pseudo::After].into_iter().filter_map(move |p| dom.pseudo_style(n, p).map(std::rc::Rc::as_ptr))
}

/// The element of the pseudo-element whose box is the last one of a path of fragments or is around that one.
/// `None`: each such box is in the fragment of its element, or the last fragment has a node.
pub(crate) fn pseudo_owner(dom: &Dom, path: &[&Fragment]) -> Option<NodeId> {
    let bare = path.iter().rposition(|f| node_of(f).is_some()).map_or(0, |i| i + 1);
    let style = path[bare..].iter().rev().find_map(|f| placed_pseudo(f))?;
    // The containing block is around the element in the flat tree.
    let around = path[..bare].last().and_then(|f| node_of(f)).or_else(|| dom.root_element())?;
    let has = |n: &NodeId| generated(dom, *n).any(|s| s == style);
    Some(around).filter(has).or_else(|| dom.flat_descendants(around).into_iter().find(has))
}

/// The elements of the fragments without a node, and the number of the fragments and of the nodes that the function
/// visited. An anonymous box belongs to the element around it.
fn owners(root: &Fragment, dom: &Dom) -> (HashMap<*const Fragment, NodeId>, u64) {
    #[derive(Clone, Copy)]
    enum Around {
        None,
        Node(NodeId),
        Pseudo(*const ComputedStyle),
    }
    let (mut owners, mut waiting) = (HashMap::new(), Vec::new());
    let mut visited = 0;
    let mut stack = vec![(root, Around::None)];
    while let Some((f, around)) = stack.pop() {
        visited += 1;
        let own = match (node_of(f), placed_pseudo(f)) {
            (Some(n), _) => Around::Node(n),
            (None, Some(style)) => Around::Pseudo(style),
            (None, None) => around,
        };
        match own {
            Around::Node(n) if node_of(f).is_none() => drop(owners.insert(f as *const Fragment, n)),
            Around::Pseudo(style) => waiting.push((f as *const Fragment, style)),
            _ => {}
        }
        stack.extend(f.children.iter().map(|c| (c, own)));
    }
    if let Some(top) = dom.root_element().filter(|_| !waiting.is_empty()) {
        let nodes = dom.flat_descendants(top);
        visited += nodes.len() as u64;
        let styles: HashMap<_, _> = std::iter::once(top).chain(nodes).flat_map(|n| generated(dom, n).map(move |s| (s, n))).collect();
        owners.extend(waiting.into_iter().filter_map(|(f, style)| Some((f, *styles.get(&style)?))));
    }
    (owners, visited)
}

fn find_path<'f>(f: &'f Fragment, target: *const Fragment, path: &mut Vec<&'f Fragment>) -> bool {
    if crate::guard::stack_low() {
        return false;
    }
    path.push(f);
    if std::ptr::eq(f, target) || f.children.iter().any(|c| find_path(c, target, path)) {
        return true;
    }
    path.pop();
    false
}

/// The range of the scroll offset of a box: `min` is the smallest offset and `max` is the largest.
///
/// The scroll origin is the start of the content (CSSOM View, "scrolling area"). The content of a box from
/// left to right overflows to the right: `min.x` is zero. The content of a box with `direction: rtl` overflows
/// to the left: `max.x` is zero, and `min.x` is zero or negative. The same is true for the block axis of a box
/// with `writing-mode: vertical-rl`, and for the inline axis of each vertical writing mode.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollRange {
    pub min: Point,
    pub max: Point,
}

impl ScrollRange {
    pub fn clamp(&self, p: Point) -> Point {
        Point::new(p.x.clamp(self.min.x, self.max.x), p.y.clamp(self.min.y, self.max.y))
    }

    /// The size of the range.
    pub fn size(&self) -> Point {
        Point::new(self.max.x - self.min.x, self.max.y - self.min.y)
    }
}

/// True if the style has a background that shows.
fn has_background(style: &ComputedStyle) -> bool {
    !style.background_color.resolve(style.color).is_transparent() || style.background_image.0.iter().any(|i| !matches!(i, BgImage::None))
}

/// Calls `run` with the border box of each visible cell in a part of a table. `pos` is the place of the part.
fn each_cell(f: &Fragment, pos: Point, run: &mut dyn FnMut(Rect)) {
    for c in &f.children {
        let Some(b) = c.as_box() else { continue };
        let at = Point::new(pos.x + c.rect.x, pos.y + c.rect.y);
        match b.role {
            "cell" if b.style.visibility == Visibility::Visible => run(Rect::new(at.x, at.y, c.rect.width, c.rect.height)),
            // The depth is at most two: the row groups and the rows.
            "row" | "row-group" => each_cell(c, at, run),
            _ => {}
        }
    }
}

/// The sides at which the content of a box overflows: true for the left side (and not the right side), and true
/// for the top side (and not the bottom side). The content overflows at the block end and at the inline end.
pub(crate) fn overflow_sides(f: &Fragment) -> (bool, bool) {
    use crate::writing::Mode;
    let rtl = f.as_box().is_some_and(|b| b.style.direction == crate::style::Direction::Rtl);
    match f.flow() {
        Mode::Htb => (rtl, false),
        Mode::Vrl => (true, rtl),
        Mode::Vlr => (false, rtl),
        Mode::Slr => (false, !rtl),
    }
}

/// The range of the scroll offset that a box fragment has if it is a scroll container: the part of its
/// scrollable overflow that is not in its padding box, on the end sides.
pub fn overflow_range(f: &Fragment) -> ScrollRange {
    let Some(b) = f.as_box() else { return ScrollRange::default() };
    let p = f.padding_box();
    let mut o = b.overflow;
    // The rectangle of another box than a scroll container contains its border box: content that ends in the border does
    // not count.
    if !b.style.scrolls() {
        let end = |end: f32, own: f32, pad: f32| if end > own { end } else { pad };
        let start = |start: f32, pad: f32| if start < 0.0 { start } else { pad };
        let (mut right, mut bottom) = (end(o.right(), f.rect.width, p.right()), end(o.bottom(), f.rect.height, p.bottom()));
        (o.x, o.y) = (start(o.x, p.x), start(o.y, p.y));
        // The captions of a table are outside of its border, and the collapsed borders are in the overflow.
        if let BoxContent::Table(table) = &b.content {
            let around = |r: Rect, (x, y): (f32, f32)| (x.max(r.right()), y.max(r.bottom()));
            (right, bottom) = f.children.iter().filter(|c| c.as_box().is_some_and(|b| b.role == "caption")).fold((right, bottom), |m, c| around(c.rect, m));
            if table.lines.is_some() {
                (right, bottom) = around(Rect::new(0.0, 0.0, f.rect.width, f.rect.height), (right, bottom));
                (o.x, o.y) = (o.x.min(0.0), o.y.min(0.0));
            }
        }
        (o.width, o.height) = (right - o.x, bottom - o.y);
    }
    let (left, top) = overflow_sides(f);
    let mut range = ScrollRange::default();
    if left {
        range.min.x = (o.x - p.x).min(0.0);
    } else {
        range.max.x = (o.right() - p.right()).max(0.0);
    }
    if top {
        range.min.y = (o.y - p.y).min(0.0);
    } else {
        range.max.y = (o.bottom() - p.bottom()).max(0.0);
    }
    range
}

/// The range of the scroll offset of the viewport, from the fragment of the viewport. The direction and the
/// writing mode of the fragment are the principal direction and the principal writing mode of the document.
pub fn viewport_range(f: &Fragment, view: GSize) -> ScrollRange {
    let Some(b) = f.as_box() else { return ScrollRange::default() };
    let o = b.overflow;
    let (left, top) = overflow_sides(f);
    let mut range = ScrollRange::default();
    if left {
        range.min.x = o.x.min(0.0);
    } else {
        range.max.x = (o.right() - view.width).max(0.0);
    }
    if top {
        range.min.y = o.y.min(0.0);
    } else {
        range.max.y = (o.bottom() - view.height).max(0.0);
    }
    range
}

/// The range of the scroll offset of a scroll container. `None` for other fragments and for the viewport
/// fragment: the page keeps the range of the viewport.
pub fn scroll_range(f: &Fragment) -> Option<ScrollRange> {
    let b = f.as_box()?;
    (b.role != "viewport" && b.style.scrolls() && !b.inline).then(|| {
        let mut range = overflow_range(f);
        // An axis with `overflow: clip` does not scroll.
        let (x, y) = b.style.used_overflow();
        if x == Overflow::Clip {
            (range.min.x, range.max.x) = (0.0, 0.0);
        }
        if y == Overflow::Clip {
            (range.min.y, range.max.y) = (0.0, 0.0);
        }
        range
    })
}

/// `scroll_range`, also for a text control: the fragment tree does not have its text.
pub(crate) fn range_of(f: &Fragment, input: &PaintInput) -> Option<ScrollRange> {
    let of_text = || f.as_box().and_then(|b| input.ranges.get(&b.node?)).copied();
    if input.ranges.is_empty() { None } else { of_text() }.or_else(|| scroll_range(f))
}

/// True if a point is in a rectangle with round corners.
fn rounded_contains(rect: &Rect, radii: &Radii, p: Point) -> bool {
    if !rect.contains(p.x, p.y) {
        return false;
    }
    let corners = [
        (rect.x, rect.y, 1.0, 1.0),
        (rect.right(), rect.y, -1.0, 1.0),
        (rect.right(), rect.bottom(), -1.0, -1.0),
        (rect.x, rect.bottom(), 1.0, -1.0),
    ];
    for ((cx, cy, sx, sy), (rx, ry)) in corners.into_iter().zip(radii.0) {
        if rx <= 0.0 || ry <= 0.0 {
            continue;
        }
        // The distance from the center of the ellipse of the corner, as a part of the radius.
        let dx = (cx + sx * rx - p.x) * sx / rx;
        let dy = (cy + sy * ry - p.y) * sy / ry;
        if dx > 0.0 && dy > 0.0 && dx * dx + dy * dy > 1.0 {
            return false;
        }
    }
    true
}

/// The product of two matrices: the result does `b` first, and then `a`.
pub(crate) fn mul(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

/// The bounds of a rectangle after a transform. A result that is not finite gives the rectangle without a change.
pub(crate) fn bounds(m: &[f32; 6], r: Rect) -> Rect {
    let corner = |x: f32, y: f32| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
    let points = [corner(r.x, r.y), corner(r.right(), r.y), corner(r.x, r.bottom()), corner(r.right(), r.bottom())];
    if points.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
        return r;
    }
    let (x0, x1) = points.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
    let (y0, y1) = points.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// The inverse of a matrix `[a, b, c, d, e, f]`, or `None` if the matrix has no inverse.
pub fn invert(m: [f32; 6]) -> Option<[f32; 6]> {
    let det = m[0] * m[3] - m[1] * m[2];
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

/// Builds the display list of a page. `root` is the fragment of the viewport.
pub fn build(root: &Fragment, input: &PaintInput) -> DisplayList {
    build_within(root, input, usize::MAX).map_or_else(DisplayList::default, |r| r.0)
}

/// Builds the display list of a document whose items can have `room` bytes. The items of the child frames are
/// copies, and they do not count: each document counts its own items (docs/browser-design.md, section 9, "The
/// layout limit"). Returns the list and the bytes of the items of the document. `None`: the items need more
/// bytes. The builder stops soon after it knows this.
pub(crate) fn build_within(root: &Fragment, input: &PaintInput, room: usize) -> Option<(DisplayList, usize)> {
    let mut b = Builder { input, owners: None, items: Vec::new(), hit: None, mask: None, room, bytes: 0, seen: 0, text: TextShapes::new(), space: None, planes: None, late_parts: Vec::new(), reflected: 0, build: next_build() };
    b.context(root, Point::default(), true);
    if b.full() {
        return None;
    }
    Some((DisplayList { items: b.items, background: canvas_color(root, input.dom) }, b.bytes))
}

/// The bytes of one display item.
fn item_bytes(item: &DisplayItem) -> usize {
    std::mem::size_of::<DisplayItem>()
        + match item {
            DisplayItem::Text { text, .. } => text.capacity(),
            DisplayItem::Gradient { gradient, .. } => std::mem::size_of_val(gradient.stops.as_slice()),
            DisplayItem::PushClipPolygon { points, .. } => std::mem::size_of_val(points.as_slice()),
            DisplayItem::PushEffect { filters, backdrop, mask, .. } => {
                let bytes = |list: &[Filter]| {
                    let own = |f: &Filter| if let Filter::Svg { filter, .. } = f { filter.bytes() } else { 0 };
                    std::mem::size_of_val(list) + list.iter().map(own).sum::<usize>()
                };
                let mask = mask.iter().flat_map(|m| &m.layers).flat_map(|l| &l.items).map(item_bytes).sum::<usize>();
                bytes(filters) + backdrop.as_ref().map_or(0, |b| std::mem::size_of::<super::Backdrop>() + bytes(&b.filters)) + mask
            }
            _ => 0,
        }
}

/// True if the root element or `body` gives the canvas a background color.
pub(crate) fn has_canvas_color(root: &Fragment, dom: &Dom) -> bool {
    let Some(html) = root.children.first().and_then(|f| f.as_box()) else { return false };
    if !html.style.background_color.resolve(html.style.color).is_transparent() {
        return true;
    }
    dom.root_element()
        .and_then(|r| dom.children(r).find(|c| dom.is_html(*c, "body")))
        .and_then(|b| dom.style(b))
        .is_some_and(|s| !s.background_color.resolve(s.color).is_transparent())
}

/// True if the used color scheme of the document is dark: the color scheme of the root element.
pub(crate) fn is_dark(dom: &Dom) -> bool {
    dom.root_element().and_then(|r| dom.style(r)).is_some_and(|s| s.inherited.dark)
}

/// The background of the canvas: the background color of the root element, or of `body` if the root has none.
/// Without a color, the canvas has the color of the color scheme.
fn canvas_color(root: &Fragment, dom: &Dom) -> Color {
    let base = if is_dark(dom) { crate::css::color::DARK_CANVAS } else { Color::WHITE };
    let Some(html) = root.children.first().and_then(|f| f.as_box()) else { return base };
    let color = html.style.background_color.resolve(html.style.color);
    if !color.is_transparent() {
        return color;
    }
    let body = dom
        .root_element()
        .and_then(|r| dom.children(r).find(|c| dom.is_html(*c, "body")))
        .and_then(|b| dom.style(b))
        .map(|s| s.background_color.resolve(s.color));
    match body {
        Some(c) if !c.is_transparent() => c,
        _ => base,
    }
}

/// The `PushEffect` item of a stacking context, or `None` if the box needs no group with effects. `bounds` has
/// the items of the box. The group has the opacity of the box, so the box needs no `PushOpacity`.
///
/// A stacking context is an isolated group (Compositing and Blending 1, section 3.2): a box with a blend mode
/// blends only with the items of its stacking context. The builder makes a group for a stacking context only if
/// a box of its `entries` has a blend mode; for the others the group changes no pixel.
fn effect_of(input: &PaintInput, style: &ComputedStyle, rect: Rect, bounds: Rect, entries: &[Entry], mask: Option<Box<super::GroupMask>>, owner: Option<NodeId>) -> Option<DisplayItem> {
    // A list that names an element that is not there shows the box without the filter.
    let mut svg = |url: &str| {
        let filter = (input.filter)(url.strip_prefix('#')?, owner, [rect.width, rect.height], style.used_zoom())?;
        Some(Filter::Svg { filter, origin: Point::new(rect.x, rect.y), zoom: style.used_zoom() })
    };
    let filters = paint_filters(&style.filter, style.color, &mut svg).unwrap_or_default();
    let backdrop = paint_filters(&style.backdrop_filter, style.color, &mut svg)
        .filter(|f| !f.is_empty())
        .map(|filters| Box::new(super::Backdrop { rect, radii: border_radii(style, &rect), filters }));
    let blend = style.mix_blend_mode;
    let isolates = entries.iter().any(|e| e.real && e.frag.as_box().is_some_and(|b| b.style.mix_blend_mode != BlendMode::Normal));
    if filters.is_empty() && backdrop.is_none() && blend == BlendMode::Normal && !isolates && mask.is_none() {
        return None;
    }
    Some(DisplayItem::PushEffect { bounds, opacity: style.opacity, filters, blend, backdrop, mask })
}

/// The reference boxes of a shape. `rect` is the border box.
pub(crate) fn shape_boxes(b: &BoxFrag, rect: Rect) -> Boxes {
    let radii = border_radii(&b.style, &rect);
    // The corners of the margin box (CSS Shapes 1, section 2.2): a corner without a radius stays without one.
    // A radius that is smaller than the margin grows by less than the margin.
    let one = |r: f32, m: f32| if r >= m { (r + m).max(0.0) } else { r + m * (1.0 + (r / m - 1.0).powi(3)) };
    let grow = |r: (f32, f32), x: f32, y: f32| if r.0 > 0.0 && r.1 > 0.0 { (one(r.0, x), one(r.1, y)) } else { r };
    let m = &b.margin;
    let margin = Radii([grow(radii.0[0], m.left, m.top), grow(radii.0[1], m.right, m.top), grow(radii.0[2], m.right, m.bottom), grow(radii.0[3], m.left, m.bottom)]);
    Boxes {
        margin: (rect.inset(&Edges::new(-m.top, -m.right, -m.bottom, -m.left)), margin),
        border: (rect, radii),
        padding: layer_box(b, rect, radii, BgBox::PaddingBox),
        content: layer_box(b, rect, radii, BgBox::ContentBox),
    }
}

/// A box of a layer of a background or of a mask, with its corners. `rect` and `radii` are of the border box.
fn layer_box(b: &BoxFrag, rect: Rect, radii: Radii, kind: BgBox) -> (Rect, Radii) {
    let padding = || (rect.inset(&b.own_border()), radii.shrink(&b.own_border()));
    match kind {
        BgBox::BorderBox | BgBox::Text | BgBox::NoClip => (rect, radii),
        BgBox::PaddingBox => padding(),
        BgBox::ContentBox => (padding().0.inset(&b.padding), padding().1.shrink(&b.padding)),
    }
}

/// The box that gives an image its place. A fragment of an inline box shows its part of the image of the full box.
fn layer_origin(b: &BoxFrag, rect: Rect, kind: BgBox) -> Rect {
    let Some(s) = &b.slice else { return layer_box(b, rect, Radii::ZERO, kind).0 };
    let whole = rect.inset(&Edges::new(-s.outside.top, -s.outside.right, -s.outside.bottom, -s.outside.left));
    match kind {
        BgBox::PaddingBox => whole.inset(&s.border),
        BgBox::ContentBox => whole.inset(&s.border).inset(&s.padding),
        _ => whole,
    }
}

/// True for a box with a mask that is an icon: a box that shows only its background color through one image. The
/// paint gives the image that color, so a host needs no group for it.
fn tints(f: &Fragment, style: &ComputedStyle) -> bool {
    let border = [style.border_top_style, style.border_right_style, style.border_bottom_style, style.border_left_style];
    style.mask_image.0.len() == 1
        && style.mask_image.0[0].url().is_some_and(|u| !u.starts_with('#'))
        && *style.mask_mode.get(0) != MaskMode::Luminance
        && *style.mask_origin.get(0) == BgBox::BorderBox
        && *style.mask_clip.get(0) == BgBox::BorderBox
        && style.background_image.0.iter().all(|i| matches!(i, BgImage::None))
        && *style.background_clip.get(0) == BgBox::BorderBox
        && f.children.iter().all(|c| matches!(c.kind, FragKind::Line) && c.children.is_empty())
        && !border.iter().any(|b| b.is_visible())
        && style.border_image_source == BgImage::None
        && style.mask_box.source == BgImage::None
        && style.box_reflect.is_none()
        && !style.outline_style.line.is_visible()
        && style.box_shadow.is_empty()
}

/// The clip of the `clip` property, which applies only to an absolutely positioned box (CSS Masking 1, section 9).
/// `rect` is the border box.
fn rect_clip(b: &BoxFrag, rect: Rect) -> Option<Rect> {
    let [top, right, bottom, left] = b.style.clip.filter(|_| matches!(b.style.position, Position::Absolute | Position::Fixed))?;
    let (x, y) = (left.unwrap_or(0.0), top.unwrap_or(0.0));
    let (right, bottom) = (right.unwrap_or(rect.width), bottom.unwrap_or(rect.height));
    Some(Rect::new(rect.x + x, rect.y + y, (right - x).max(0.0), (bottom - y).max(0.0)))
}

/// True for the fragment of a `fieldset` with a rendered legend: the legend is its first child.
fn is_fieldset(f: &Fragment) -> bool {
    f.as_box().is_some_and(|b| matches!(b.content, BoxContent::Fieldset(_)))
}

/// The box that the decorations of a `fieldset` paint, and its place in the fragment: it starts where the middle of
/// its border is in the middle of the legend, and it has the border widths of the style.
fn fieldset_box(f: &Fragment, b: &BoxFrag, legend: Rect) -> (Fragment, Point) {
    use crate::writing::Mode;
    let widths = b.style.border_widths();
    let mode = Mode::of(b.style.writing_mode);
    let (width, size) = match mode {
        Mode::Htb => (widths.top, legend.height),
        Mode::Vrl => (widths.right, legend.width),
        Mode::Vlr | Mode::Slr => (widths.left, legend.width),
    };
    let shift = ((size - width) / 2.0).max(0.0);
    let (w, h) = (f.rect.width, f.rect.height);
    let (rect, gap) = match mode {
        Mode::Htb => (Rect::new(0.0, shift, w, (h - shift).max(0.0)), Rect::new(legend.x, 0.0, legend.width, width)),
        Mode::Vrl => {
            let w = (w - shift).max(0.0);
            (Rect::new(0.0, 0.0, w, h), Rect::new(w - width, legend.y, width, legend.height))
        }
        Mode::Vlr | Mode::Slr => (Rect::new(shift, 0.0, (w - shift).max(0.0), h), Rect::new(0.0, legend.y, width, legend.height)),
    };
    let own = BoxFrag { border: widths, content: BoxContent::BorderGap(gap), ..b.clone() };
    (Fragment::new_box(rect, own), Point::new(rect.x, rect.y))
}

/// A new number for a build of a display list or for a hit test. No two builds of a thread get the same number, and
/// a fragment tree stays on one thread.
fn next_build() -> u64 {
    thread_local!(static BUILDS: Cell<u64> = const { Cell::new(0) });
    BUILDS.with(|b| {
        b.set(b.get() + 1);
        b.get()
    })
}

/// A clip that keeps `rect` without `gap`: one polygon that goes around the two rectangles (the even-odd rule).
fn clip_around(rect: Rect, gap: Rect) -> DisplayItem {
    let around = |r: Rect| {
        let (x, y, right, bottom) = (r.x, r.y, r.right(), r.bottom());
        [Point::new(x, y), Point::new(right, y), Point::new(right, bottom), Point::new(x, bottom), Point::new(x, y)]
    };
    let points = around(rect).into_iter().chain(around(gap)).collect();
    DisplayItem::PushClipPolygon { points, even_odd: true }
}

/// The radii of the border box. A percentage is a fraction of the size of the box. Radii that overlap get smaller.
fn border_radii(style: &ComputedStyle, rect: &Rect) -> Radii {
    // Most boxes have no radius. The paint asks for the radii of each box more than one time.
    let corners = [&style.border_top_left_radius, &style.border_top_right_radius, &style.border_bottom_right_radius, &style.border_bottom_left_radius];
    if corners.iter().all(|c| c[0].is_zero() || c[1].is_zero()) {
        return Radii::ZERO;
    }
    let get = |v: &[crate::css::values::LP; 2]| (v[0].resolve(rect.width).max(0.0), v[1].resolve(rect.height).max(0.0));
    let radii = [
        get(&style.border_top_left_radius),
        get(&style.border_top_right_radius),
        get(&style.border_bottom_right_radius),
        get(&style.border_bottom_left_radius),
    ];
    if radii.iter().all(|r| r.0 == 0.0 || r.1 == 0.0) {
        return Radii::ZERO;
    }
    Radii(radii).fit(rect)
}

/// The matrix of the transforms of a box at `rect` (page coordinates), with all three dimensions.
pub(crate) fn transform_matrix_3d(style: &ComputedStyle, rect: &Rect, around: Option<&Boxes>) -> Matrix4 {
    let [x, y, z] = &style.transform_origin;
    let size = (rect.width, rect.height);
    let with = |m: Matrix4, list: &Rc<[TransformOp<LP>]>| if list.is_empty() { m } else { m.mul(&Matrix4::of_list(list, size)) };
    let mut m = [&style.translate, &style.rotate, &style.scale].into_iter().fold(Matrix4::IDENTITY, with);
    if let Some(offset) = offset_matrix(style, rect, around) {
        m = m.mul(&Matrix4::from_2d(offset));
    }
    let m = with(m, &style.transform);
    m.around((rect.x + x.resolve(rect.width)).into(), (rect.y + y.resolve(rect.height)).into(), z.px.into())
}

/// The matrix that the `perspective` of a box at `rect` gives to its children.
pub(crate) fn perspective_matrix(style: &ComputedStyle, rect: &Rect) -> Matrix4 {
    let Some(distance) = style.perspective else { return Matrix4::IDENTITY };
    let [x, y] = &style.perspective_origin;
    Matrix4::perspective(distance).around((rect.x + x.resolve(rect.width)).into(), (rect.y + y.resolve(rect.height)).into(), 0.0)
}

/// The way from the plane of a box to the plane of the page, through the transforms around the box.
#[derive(Clone, Debug, Default)]
pub(crate) enum Map {
    /// No box has a transform.
    #[default]
    None,
    Flat([f32; 6]),
    /// A box is in a space of three dimensions: the way from the plane of the box that starts the 3D rendering
    /// context, and the matrix in the context.
    Space(Rc<[Matrix4; 2]>),
}

impl Map {
    /// The map of a box in this map. `rect` is the place of the box without its transform, and `parent` is the
    /// style and the place of the nearest box around it that makes a space (`ComputedStyle::makes_space`).
    /// `around` has the boxes that its motion path reads.
    pub fn enter(self, style: &ComputedStyle, rect: &Rect, around: Option<&Boxes>, parent: Option<(&ComputedStyle, &Rect)>) -> Map {
        let parent = parent.filter(|_| style.in_space);
        if parent.is_none() && !style.has_3d_transform() {
            if !style.has_transform() {
                return self;
            }
            let own = transform_matrix(style, rect, around);
            return match self {
                Map::None => Map::Flat(own),
                Map::Flat(m) => Map::Flat(mul(m, own)),
                Map::Space(_) => Map::Space(Rc::new([self.plane(), Matrix4::from_2d(own)])),
            };
        }
        let mut own = transform_matrix_3d(style, rect, around);
        if let Some((parent, rect)) = parent {
            own = perspective_matrix(parent, rect).mul(&own);
        }
        Map::Space(Rc::new(match &self {
            Map::Space(of) if parent.is_some_and(|(s, _)| s.preserves_3d()) => [of[0], of[1].mul(&own)],
            _ => [self.plane(), own],
        }))
    }

    /// The matrix from the plane of the box to the page.
    fn plane(&self) -> Matrix4 {
        match self {
            Map::None => Matrix4::IDENTITY,
            Map::Flat(m) => Matrix4::from_2d(*m),
            Map::Space(of) => of[0].mul(&of[1].flatten()),
        }
    }

    /// The map as a matrix of two dimensions. A perspective does not count.
    pub fn affine(&self) -> [f32; 6] {
        match self {
            Map::None => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            Map::Flat(m) => *m,
            Map::Space(_) => self.plane().homography().near(0.0, 0.0),
        }
    }

    /// The bounds of a rectangle of the box in the plane of the page.
    pub fn bounds(&self, r: Rect) -> Rect {
        match self {
            Map::None => r,
            Map::Flat(m) => bounds(m, r),
            Map::Space(_) => self.plane().homography().bounds(&r),
        }
    }
}

/// The matrix of the transforms of a box at `rect` (page coordinates). A transform of three dimensions has
/// `transform_matrix_3d` (`ComputedStyle::has_3d_transform`).
pub(crate) fn transform_matrix(style: &ComputedStyle, rect: &Rect, around: Option<&Boxes>) -> [f32; 6] {
    let ox = rect.x + style.transform_origin[0].resolve(rect.width);
    let oy = rect.y + style.transform_origin[1].resolve(rect.height);
    // The properties `translate`, `rotate`, and `scale` come before the list of `transform`, in this order.
    let m = [&style.translate, &style.rotate, &style.scale].into_iter().fold([1.0, 0.0, 0.0, 1.0, ox, oy], |m, list| with_list(m, list, rect));
    let m = offset_matrix(style, rect, around).map_or(m, |offset| mul(m, offset));
    mul(with_list(m, &style.transform, rect), [1.0, 0.0, 0.0, 1.0, -ox, -oy])
}

/// The matrix of the motion path. The origin is the point of `transform-origin`.
fn offset_matrix(style: &ComputedStyle, rect: &Rect, around: Option<&Boxes>) -> Option<[f32; 6]> {
    let ([x, y], angle, [dx, dy]) = style.offset_transform(rect, around)?;
    let (s, c) = angle.to_radians().sin_cos();
    Some(mul([c, s, -s, c, x, y], [1.0, 0.0, 0.0, 1.0, dx, dy]))
}

/// `m` with the functions of a list of two dimensions.
fn with_list(mut m: [f32; 6], list: &[TransformOp<LP>], rect: &Rect) -> [f32; 6] {
    for op in list {
        let t = match op {
            TransformOp::Translate(x, y) => [1.0, 0.0, 0.0, 1.0, x.resolve(rect.width), y.resolve(rect.height)],
            TransformOp::Scale(x, y) => [*x, 0.0, 0.0, *y, 0.0, 0.0],
            TransformOp::Rotate(deg) => {
                let (s, c) = deg.to_radians().sin_cos();
                [c, s, -s, c, 0.0, 0.0]
            }
            TransformOp::Skew(x, y) => [1.0, y.to_radians().tan(), x.to_radians().tan(), 1.0, 0.0, 0.0],
            TransformOp::Matrix(m) => *m,
            _ => continue,
        };
        m = mul(m, t);
    }
    m
}

/// Adds an entry for the scroll bars of `f` after the entries from `from` on, which are the boxes in `f`.
#[inline(never)]
fn defer_parts<'f>(f: &'f Fragment, pos: Point, from: usize, clips: &[BoxClip], out: &mut Vec<Entry<'f>>) {
    if !f.as_box().is_some_and(|b| b.style.scrolls()) {
        return;
    }
    let Some((z, order)) = out[from..].iter().map(|e| (e.z, e.order)).max().filter(|(z, _)| *z >= 0) else { return };
    out.push(Entry { frag: f, off: pos, clips: clips.to_vec(), z, order, real: false, parts: true });
}

/// The triangle of a disclosure symbol. It points to the block end of the list item (open) or to the inline end (closed).
fn disclosure(ty: Bullet, style: &ComputedStyle, r: Rect) -> Vec<Point> {
    let side = if ty == Bullet::Open { 2 } else { 1 };
    // The points of the triangle that points down. The tip has a distance of 0.14 from the side if it points to the inline end.
    let (base, tip) = if ty == Bullet::Open { (0.07, 0.93) } else { (0.0, 0.86) };
    let side = crate::writing::physical_side(crate::writing::Mode::of(style.writing_mode), style.direction, side);
    [(0.0, base), (0.5, tip), (1.0, base)]
        .map(|(a, b)| match side {
            0 => (a, 1.0 - b),
            1 => (b, a),
            2 => (a, b),
            _ => (1.0 - b, a),
        })
        .map(|(x, y)| Point::new(r.x + x * r.width, r.y + y * r.height))
        .to_vec()
}

impl<'a> Builder<'a> {
    /// True if the items of the document have more bytes than the builder can make. The walk of the fragments
    /// asks at each fragment, and it stops then.
    fn full(&mut self) -> bool {
        // The builder can take its last items away again (an empty group): then the count is too large by
        // their bytes.
        self.seen = self.seen.min(self.items.len());
        self.bytes += self.items[self.seen..].iter().map(item_bytes).sum::<usize>();
        self.seen = self.items.len();
        self.bytes > self.room
    }

    fn push_clip(&mut self, rect: Rect, radii: Radii) {
        if let Some(h) = &mut self.hit {
            let inside = h.points.last().copied().flatten().is_some_and(|p| rounded_contains(&rect, &radii, p));
            h.add_clip(inside);
            return;
        }
        self.items.push(DisplayItem::PushClip { rect, radii });
    }

    fn push_box_clip(&mut self, clip: &BoxClip) {
        match &clip.polygon {
            None => self.push_clip(clip.rect, clip.radii),
            Some(polygon) => match &mut self.hit {
                None => self.push_polygon(polygon.as_ref().clone()),
                Some(h) => {
                    let inside = h.points.last().copied().flatten().is_some_and(|p| h.clip_has(polygon, p));
                    h.add_clip(inside);
                }
            },
        }
    }

    fn push_polygon(&mut self, (points, even_odd): Polygon) {
        match &mut self.hit {
            Some(h) => {
                let inside = h.points.last().copied().flatten().is_some_and(|p| h.polygon_has(&(points, even_odd), p));
                h.add_clip(inside);
            }
            None => self.items.push(DisplayItem::PushClipPolygon { points, even_odd }),
        }
    }

    /// Starts the clip of `clip-path`. `rect` is the border box.
    #[inline(never)]
    fn push_clip_path(&mut self, shape: &Shape<LP>, b: &BoxFrag, rect: Rect) {
        match shape.outline(&shape_boxes(b, rect)) {
            Outline::Rounded(rect, radii) => self.push_clip(rect, radii),
            Outline::Polygon(points, even_odd) => self.push_polygon((points, even_odd)),
        }
    }

    /// Ends a clip. A clip without items is removed from the list.
    fn pop_clip(&mut self) {
        if let Some(h) = &mut self.hit {
            if h.clips.pop() == Some(false) {
                h.outside -= 1;
            }
            return;
        }
        if matches!(self.items.last(), Some(DisplayItem::PushClip { .. } | DisplayItem::PushClipPolygon { .. })) {
            self.items.pop();
        } else {
            self.items.push(DisplayItem::PopClip);
        }
    }

    fn scroll_of(&self, f: &Fragment) -> Point {
        match f.as_box() {
            Some(b) if b.role == "viewport" => self.input.scroll,
            Some(b) => self.facts(b).scroll,
            None => Point::default(),
        }
    }

    /// The facts of a box. The first walk of the build that visits the box reads them, and the other walks use them.
    fn facts(&self, b: &BoxFrag) -> Facts {
        if let Some((_, facts)) = b.paint.0.get().filter(|(build, _)| *build == self.build) {
            return facts;
        }
        let style = &b.style;
        let stacks = style.stacks(b.inline);
        let facts = Facts {
            separate: style.is_positioned() || stacks,
            stacks,
            clips: (style.clips_overflow() || style.containment(b.inline).has(Contain::PAINT)) && !b.inline,
            scroll: b.node.map(|n| self.input.dom.scroll_offset(n)).unwrap_or_default(),
            control: b.node.is_some_and(|n| self.input.controls.contains_key(&n)),
        };
        b.paint.0.set(Some((self.build, facts)));
        facts
    }

    /// Records a fragment for the hit test if the point is in the rectangle.
    fn region(&mut self, f: &Fragment, rect: Rect, radii: Radii, edge: Option<&Edge>, style: &ComputedStyle) {
        let Some(h) = &mut self.hit else { return };
        h.visited.set(h.visited.get() + 1);
        let inside = |p: &Point| match edge {
            None => rounded_contains(&rect, &radii, *p),
            Some(edge) => rect.contains(p.x, p.y) && {
                let (points, even_odd) = edge.outer(0.0);
                polygon_contains(&points, even_odd, *p)
            },
        };
        if let Some(p) = h.point().filter(inside) {
            let takes = style.visibility == Visibility::Visible && style.pointer_events != PointerEvents::None;
            let svg = f.as_box().and_then(|b| b.node).filter(|n| crate::svg::inline::is_svg(self.input.dom, *n, "svg"));
            if (!takes && svg.is_none()) || h.is_inert(self.input.dom, f) {
                return;
            }
            // The root element is a stacking context, so it is below each other box, also below a box with a negative
            // `z-index` that paints before it here. The viewport stands for it.
            if !h.found.is_empty() && f.as_box().and_then(|b| b.node).is_some_and(|n| self.input.dom.root_element() == Some(n)) {
                return;
            }
            // An element of the drawing can take the point also if the `svg` element does not.
            let shapes = svg.zip(f.as_box()).map_or_else(Vec::new, |(n, b)| {
                let content = rect.inset(&b.border).inset(&b.padding);
                (self.input.shape)(n, Point::new(p.x - content.x, p.y - content.y), GSize::new(content.width, content.height), h.all)
            });
            if !takes && shapes.is_empty() {
                return;
            }
            let f = f as *const Fragment;
            h.add_found(takes.then_some((f, None)).into_iter().chain(shapes.into_iter().rev().map(|n| (f, Some(n)))));
            if let Some(search) = &mut h.parts {
                search.cover();
            }
        }
    }

    /// The work of the polygons of an edge counts in the hit test.
    fn count_steps(&self, edge: &Edge) {
        if let Some(h) = &self.hit {
            h.visited.set(h.visited.get() + edge.steps());
        }
    }

    /// The clip of a box for its content, in page coordinates: the padding box, or the edge that
    /// `overflow-clip-margin` gives to `overflow: clip` and to paint containment (CSS Overflow 4, section 3.2).
    fn clip_of(&self, f: &Fragment, pos: Point) -> Option<BoxClip> {
        let b = f.as_box().filter(|b| self.facts(b).clips)?;
        let contained = b.style.containment(b.inline).has(Contain::PAINT);
        let border_box = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        let radii = border_radii(&b.style, &border_box);
        let (padding_box, inner) = (border_box.inset(&b.border), radii.shrink(&b.border));
        let edge = Edge::of(b, border_box, radii);
        let polygon = |extra: Edges, rect: &Rect| {
            let edge = edge.as_ref()?;
            let polygon = edge.clip(&extra, rect);
            self.count_steps(edge);
            Some(Rc::new(polygon))
        };
        if b.style.scrolls() {
            return Some(BoxClip { rect: padding_box, radii: inner, polygon: polygon(Edges::default(), &padding_box) });
        }
        let margin = b.style.overflow_clip_margin;
        let (area, edge_radii) = match margin.edge {
            BgBox::ContentBox => (padding_box.inset(&b.padding), inner.shrink(&b.padding)),
            BgBox::BorderBox => (border_box, radii),
            _ => (padding_box, inner),
        };
        let mut rect = area.inset(&Edges::new(-margin.distance, -margin.distance, -margin.distance, -margin.distance));
        let mut radii = edge_radii.grow(margin.distance);
        // An axis without a clip has no edge, and the box clips only the other axis with a straight line.
        const FAR: f32 = 1e7;
        let (x, y) = b.style.used_overflow();
        if !contained && x == Overflow::Visible {
            (rect.x, rect.width, radii) = (-FAR, 2.0 * FAR, Radii::ZERO);
        }
        if !contained && y == Overflow::Visible {
            (rect.y, rect.height, radii) = (-FAR, 2.0 * FAR, Radii::ZERO);
        }
        let p = padding_box;
        let extra = Edges::new(rect.y - p.y, p.right() - rect.right(), p.bottom() - rect.bottom(), rect.x - p.x);
        let polygon = if rect.width < FAR && rect.height < FAR { polygon(extra, &rect) } else { None };
        Some(BoxClip { rect, radii, polygon })
    }

    /// Paints a stacking context, or a box that paints as one (a float, an atomic inline, a positioned box).
    /// `off` is the page position of the origin of the parent fragment.
    fn context(&mut self, f: &Fragment, off: Point, real: bool) {
        let space = self.space.take();
        // The stack is low (`gloria_js::guard`): the fragment and its descendants are not painted.
        // The same if the list is full.
        if crate::guard::stack_low() || self.full() {
            return;
        }
        let o = f.origin();
        let pos = Point::new(off.x + o.x, off.y + o.y);
        let Some(b) = f.as_box() else {
            self.children(f, pos, Phase::Inline);
            return;
        };
        let rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        let style = &b.style;
        // A box with an opacity of zero is not painted, but it takes pointer events.
        if style.opacity <= 0.0 && self.hit.is_none() {
            return;
        }
        let group = real && b.role != "viewport";
        if group && !b.inline && (space.is_some() || style.makes_space() || style.has_3d_transform()) {
            return self.context_3d(f, b, pos, rect, space);
        }
        let has_transform = group && style.has_transform() && !b.inline;
        if has_transform {
            let matrix = transform_matrix(style, &rect, b.around());
            match &mut self.hit {
                Some(h) => {
                    let p = h.points.last().copied().flatten();
                    let local = invert(matrix)
                        .zip(p)
                        .map(|(m, p)| Point::new(m[0] * p.x + m[2] * p.y + m[4], m[1] * p.x + m[3] * p.y + m[5]));
                    h.points.push(local);
                }
                None => self.items.push(DisplayItem::PushTransform { matrix }),
            }
        }
        self.body(f, b, pos, rect, real, None);
        if has_transform {
            match &mut self.hit {
                Some(h) => {
                    h.points.pop();
                }
                None => self.items.push(DisplayItem::PopTransform),
            }
        }
    }

    /// `context` for a box with a transform of three dimensions, with a perspective, or in a 3D rendering context.
    #[inline(never)]
    fn context_3d(&mut self, f: &Fragment, b: &BoxFrag, pos: Point, rect: Rect, space: Option<Box<Space>>) {
        let style = &b.style;
        let own = if style.has_transform() { transform_matrix_3d(style, &rect, b.around()) } else { Matrix4::IDENTITY };
        let (matrix, plane) = space.map_or((own, false), |s| (s.base.mul(&own), s.plane));
        let hidden = style.backface_visibility == BackfaceVisibility::Hidden && matrix.shows_back();
        let keeps = style.preserves_3d();
        let flat = style.perspective.map(|_| ChildSpace { base: perspective_matrix(style, &rect), own: None });
        if !keeps && !plane {
            // One picture, in the plane of the parent.
            if hidden || matrix.homography().det().abs() < 1e-9 {
                return;
            }
            let start = self.items.len();
            let Some(end) = self.open_matrix(&matrix, rect, b.overflow.translate(pos.x, pos.y).union(&rect)) else { return };
            self.body(f, b, pos, rect, true, flat.as_ref());
            if self.hit.is_none() {
                let inside = self.items.get(start + 1..).map(|items| super::space::bounds(rect, items));
                if let (Some(DisplayItem::PushProjection { bounds, .. }), Some(inside)) = (self.items.get_mut(start), inside) {
                    *bounds = bounds.union(&inside);
                }
                self.items.extend(end);
            } else if let Some(h) = &mut self.hit {
                h.points.pop();
            }
            return;
        }
        // The items of the box go into planes. The box that starts the context puts them in order.
        self.full();
        let outer = (std::mem::take(&mut self.items), self.hit.as_mut().map(HitState::take_found));
        self.seen = 0;
        let previous = (!plane).then(|| {
            let point = self.hit.as_ref().and_then(|h| h.points.last().copied().flatten());
            self.planes.replace(Box::new(Planes { list: Vec::new(), point }))
        });
        if let Some(h) = &mut self.hit {
            let point = self.planes.as_ref().and_then(|p| p.point);
            h.points.push(point.and_then(|p| matrix.homography().unproject(p)));
        }
        if keeps {
            let space = ChildSpace { base: matrix.mul(&perspective_matrix(style, &rect)), own: Some((matrix, hidden)) };
            self.body(f, b, pos, rect, true, Some(&space));
        } else if !hidden {
            self.body(f, b, pos, rect, true, flat.as_ref());
        }
        self.end_plane(&matrix, f, pos, hidden);
        if let Some(h) = &mut self.hit {
            h.points.pop();
            if let Some((found, parts)) = outer.1 {
                h.found = found;
                if let Some(search) = &mut h.parts {
                    search.found = parts;
                }
            }
        }
        self.items = outer.0;
        self.seen = self.items.len();
        if let Some(previous) = previous {
            let planes = std::mem::replace(&mut self.planes, previous);
            self.draw_planes(planes.map_or_else(Vec::new, |p| p.list));
        }
    }

    /// Puts the items that the builder made after the last call into a plane of the 3D rendering context.
    #[inline(never)]
    fn end_plane(&mut self, matrix: &Matrix4, f: &Fragment, pos: Point, hidden: bool) {
        self.full();
        let items = std::mem::take(&mut self.items);
        self.seen = 0;
        let (found, parts) = self.hit.as_mut().map_or((Vec::new(), None), HitState::take_found);
        let some = !items.is_empty() || !found.is_empty() || parts.is_some();
        let Some(planes) = self.planes.as_mut().filter(|_| !hidden && some) else { return };
        let rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        let overflow = f.as_box().map_or(rect, |b| b.overflow.translate(pos.x, pos.y).union(&rect));
        let bounds = if matrix.homography().affine().is_some() { overflow } else { super::space::bounds(overflow, &items) };
        planes.list.push(Plane { items, matrix: *matrix, rect, bounds, found, parts });
    }

    /// Paints the planes of a 3D rendering context from the back to the front.
    #[inline(never)]
    fn draw_planes(&mut self, mut planes: Vec<Plane>) {
        planes.retain(|p| p.matrix.homography().det().abs() >= 1e-9);
        for i in super::space::order(&planes) {
            let plane = &mut planes[i];
            if let Some(h) = &mut self.hit {
                let found = std::mem::take(&mut plane.found);
                let covers = !found.is_empty();
                h.add_found(found.into_iter());
                if let Some(search) = &mut h.parts {
                    if covers {
                        search.cover();
                    }
                    search.found = plane.parts.or(search.found);
                }
                continue;
            }
            let Some(end) = self.open_matrix(&plane.matrix, plane.rect, plane.bounds) else { continue };
            self.items.append(&mut plane.items);
            self.items.extend(end);
        }
        // `end_plane` counted the items.
        self.seen = self.items.len();
    }

    /// Starts a matrix, and returns the item that ends it. `None`: nothing of the plane shows. In a hit test, the
    /// point of the plane goes on the stack, and there is no item.
    fn open_matrix(&mut self, matrix: &Matrix4, rect: Rect, bounds: Rect) -> Option<Option<DisplayItem>> {
        let map = matrix.homography();
        if let Some(h) = &mut self.hit {
            let p = h.points.last().copied().flatten();
            h.points.push(p.and_then(|p| map.unproject(p)));
            return Some(None);
        }
        if let Some(matrix) = map.affine() {
            self.items.push(DisplayItem::PushTransform { matrix });
            return Some(Some(DisplayItem::PopTransform));
        }
        let m = map.0.map(|v| v as f32);
        if map.quad(&bounds).is_empty() || m.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let affine = map.near(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        self.items.push(DisplayItem::PushProjection { matrix: m, bounds, affine });
        Some(Some(DisplayItem::PopProjection))
    }

    /// Paints the content of a stacking context: the effects, the decorations, and the children. `space` is the
    /// space of the children that are in the space of the box.
    #[inline(always)] // `context` calls itself through this function for each level of the tree.
    fn body(&mut self, f: &Fragment, b: &BoxFrag, pos: Point, rect: Rect, real: bool, space: Option<&ChildSpace>) {
        let style = &b.style;
        let group = real && b.role != "viewport";
        let split_planes = space.is_some_and(|s| s.own.is_some());
        let mut entries: Vec<Entry> = Vec::new();
        if real {
            let mut clips = Vec::new();
            self.collect(f, pos, &mut clips, &mut entries);
            // Boxes with the same `z-index` paint in the order-modified document order. A box with more than one
            // fragment keeps the order of its fragments.
            entries.sort_by_key(|e| (e.z, e.order));
            self.late_parts.extend(entries.iter().filter(|e| e.parts).map(|e| e.frag as *const Fragment));
        }
        let effect = if group && self.hit.is_none() && !split_planes {
            let bounds = b.overflow.translate(pos.x, pos.y).union(&rect);
            let owner = self.owner(b);
            let mut mask = if style.has_mask() && !tints(f, style) { self.group_mask(b, owner, rect, bounds) } else { None };
            if let Some(crate::shape::Form::Url(url)) = style.clip_path.as_ref().map(|c| &c.form) {
                // A `clipPath` element: its coverage is one more layer of the mask.
                if let Some(items) = self.cover(url, "clipPath", owner, None, rect, bounds, style.used_zoom()) {
                    let layer = super::MaskLayer { items, luminance: false, composite: MaskComposite::Intersect };
                    mask.get_or_insert_with(|| Box::new(super::GroupMask { layers: Vec::new() })).layers.push(layer);
                }
            }
            if mask.as_ref().is_some_and(|m| m.layers.iter().all(|l| l.items.is_empty()) || m.layers.last().is_some_and(|l| l.items.is_empty() && l.composite == MaskComposite::Intersect)) {
                // The mask covers nothing: the box and its descendants do not show.
                return;
            }
            effect_of(self.input, style, rect, bounds, &entries, mask, owner)
        } else {
            None
        };
        let has_opacity = group && style.opacity < 1.0 && self.hit.is_none() && effect.is_none();
        let rect_clip = rect_clip(b, rect);
        if let Some(clip) = rect_clip {
            self.push_clip(clip, Radii::default());
        }
        let clip_path = style.clip_path.as_ref().filter(|c| group && !matches!(c.form, crate::shape::Form::Url(_)));
        if let Some(shape) = clip_path {
            self.push_clip_path(shape, b, rect);
        }
        if has_opacity {
            let o = b.overflow.translate(pos.x, pos.y);
            self.items.push(DisplayItem::PushOpacity { opacity: style.opacity, bounds: o.union(&rect) });
        }
        let has_effect = effect.is_some();
        let reflect = style.box_reflect.as_deref().filter(|_| group && !b.inline && self.hit.is_none() && !split_planes);
        let mut reflected = None;
        if let Some(mut item) = effect {
            if let (DisplayItem::PushEffect { filters, .. }, Some(_)) = (&mut item, reflect) {
                reflected = Some(std::mem::take(filters));
            }
            if let DisplayItem::PushEffect { bounds, opacity, backdrop, .. } = &mut item {
                // The backdrop has no polygon: a group before the box has it, in a clip.
                if let Some(edge) = backdrop.as_ref().and_then(|_| Edge::of(b, rect, border_radii(style, &rect))) {
                    let group = DisplayItem::PushEffect { bounds: *bounds, opacity: *opacity, filters: Vec::new(), blend: BlendMode::Normal, backdrop: backdrop.take(), mask: None };
                    self.push_polygon(edge.outer(0.0));
                    self.items.extend([group, DisplayItem::PopEffect]);
                    self.pop_clip();
                }
            }
            self.items.push(item);
        }
        let before = reflect.map(|_| self.start_reflect());

        self.decorations(f, pos);
        let split = entries.partition_point(|e| e.z < 0);
        let (negative, rest) = entries.split_at(split);
        for e in negative {
            self.entry_in(e, f, pos, space);
        }
        self.children(f, pos, Phase::Block);
        self.children(f, pos, Phase::Float);
        self.children(f, pos, Phase::Inline);
        self.outline(f, pos);
        for e in rest {
            self.entry_in(e, f, pos, space);
        }

        self.parts(f, pos);
        if let (Some(before), Some(reflect)) = (before, reflect) {
            let bounds = b.overflow.translate(pos.x, pos.y).union(&rect);
            self.end_reflect(before, b, reflect, rect, bounds, reflected.unwrap_or_default());
        }
        if has_opacity {
            self.items.push(DisplayItem::PopOpacity);
        }
        if has_effect {
            self.items.push(DisplayItem::PopEffect);
        }
        if clip_path.is_some() {
            self.pop_clip();
        }
        if rect_clip.is_some() {
            self.pop_clip();
        }
    }

    /// `entry` for a box of the stacking context of `f`, whose children can be in the space of `f`.
    #[inline(always)]
    fn entry_in(&mut self, e: &Entry, f: &Fragment, pos: Point, space: Option<&ChildSpace>) {
        let Some(space) = space.filter(|_| e.real && e.frag.as_box().is_some_and(|b| b.style.in_space && !b.inline)) else {
            return self.entry(e);
        };
        if let Some((matrix, hidden)) = &space.own {
            // The items of the box up to here are below the child in the paint order.
            self.end_plane(matrix, f, pos, *hidden);
        }
        self.space = Some(Box::new(Space { base: space.base, plane: space.own.is_some() }));
        self.entry(e);
        self.space = None;
    }

    fn entry(&mut self, e: &Entry) {
        for clip in &e.clips {
            self.push_box_clip(clip);
        }
        if e.parts {
            let place = e.frag as *const Fragment;
            self.late_parts.retain(|f| *f != place);
            self.parts(e.frag, e.off);
        } else {
            self.context(e.frag, e.off, e.real);
        }
        for _ in &e.clips {
            self.pop_clip();
        }
    }

    /// Finds the positioned boxes and the stacking contexts below `f` that the stacking context of `f` paints.
    fn collect<'f>(&self, f: &'f Fragment, pos: Point, clips: &mut Vec<BoxClip>, out: &mut Vec<Entry<'f>>) {
        if crate::guard::stack_low() {
            return;
        }
        let clip = self.clip_of(f, pos);
        clips.extend(clip.clone());
        let scroll = self.scroll_of(f);
        let viewport = f.as_box().is_some_and(|b| b.role == "viewport");
        let child_off = Point::new(pos.x - scroll.x, pos.y - scroll.y);
        let (above, children) = f.children.split_at(if clip.is_some() && is_fieldset(f) { 1 } else { 0 });
        if !above.is_empty() {
            // The legend of a `fieldset` is in the border: the box does not clip it and does not scroll it.
            clips.pop();
            self.collect_list(above, pos, pos, viewport, clips, out);
            clips.extend(clip.clone());
        }
        self.collect_list(children, pos, child_off, viewport, clips, out);
        if clip.is_some() {
            clips.pop();
        }
    }

    #[inline(always)] // `collect` calls itself through this function for each level of the tree.
    fn collect_list<'f>(&self, children: &'f [Fragment], pos: Point, child_off: Point, viewport: bool, clips: &mut Vec<BoxClip>, out: &mut Vec<Entry<'f>>) {
        for c in children {
            match c.as_box() {
                Some(b) if self.facts(b).separate => {
                    if b.sticky.is_hidden() {
                        continue;
                    }
                    // A fixed box does not scroll with the viewport.
                    let fixed = viewport && b.style.position == Position::Fixed;
                    let off = if fixed { pos } else { child_off };
                    // Each box of the top layer is a stacking context over the document.
                    let top = viewport && b.order >= crate::layout::tree::TOP_ORDER;
                    let real = top || self.facts(b).stacks;
                    let z = if top { i32::MAX } else { b.style.z_index.unwrap_or(0) };
                    out.push(Entry { frag: c, off, clips: clips.clone(), z, order: b.order, real, parts: false });
                    if !real {
                        // The positioned boxes inside a positioned box without `z-index` belong to this context.
                        let o = c.origin();
                        let cpos = Point::new(off.x + o.x, off.y + o.y);
                        let clip = rect_clip(b, Rect::new(cpos.x, cpos.y, c.rect.width, c.rect.height));
                        clips.extend(clip.map(|rect| BoxClip { rect, radii: Radii::default(), polygon: None }));
                        let from = out.len();
                        self.collect(c, cpos, clips, out);
                        if out.len() > from {
                            defer_parts(c, cpos, from, clips, out);
                        }
                        if clip.is_some() {
                            clips.pop();
                        }
                    }
                }
                _ => {
                    let o = c.origin();
                    let cpos = Point::new(child_off.x + o.x, child_off.y + o.y);
                    let from = out.len();
                    self.collect(c, cpos, clips, out);
                    if out.len() > from {
                        defer_parts(c, cpos, from, clips, out);
                    }
                }
            }
        }
    }

    /// Paints the children of `f` for one phase. `pos` is the page position of `f`.
    fn children(&mut self, f: &Fragment, pos: Point, phase: Phase) {
        if crate::guard::stack_low() || self.full() {
            return;
        }
        if let Some((b, items)) = f.as_box().filter(|b| self.facts(b).control).and_then(|b| Some((b, self.input.controls.get(&b.node?)?))) {
            // A text control: its text, its selection, and its caret come from the page, not from its children.
            if phase == Phase::Inline && b.style.visibility == Visibility::Visible && self.hit.is_none() {
                let border_box = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
                let padding_box = border_box.inset(&b.border);
                let content = padding_box.inset(&b.padding);
                let radii = border_radii(&b.style, &border_box);
                let edge = Edge::of(b, border_box, radii);
                let polygon = edge.as_ref().map(|e| Rc::new(e.clip(&Edges::default(), &padding_box)));
                edge.iter().for_each(|e| self.count_steps(e));
                self.push_box_clip(&BoxClip { rect: padding_box, radii: radii.shrink(&b.border), polygon });
                for item in items {
                    self.items.push(crate::input::text::translate(item, content.x, content.y));
                }
                self.pop_clip();
            }
            return;
        }
        if f.children.is_empty() {
            return;
        }
        let clip = self.clip_of(f, pos);
        // The legend of a `fieldset` is in the border: the clip of the box is for the other child.
        let (above, children) = f.children.split_at(if clip.is_some() && is_fieldset(f) { 1 } else { 0 });
        self.list(above, pos, phase);
        if let Some(clip) = &clip {
            self.push_box_clip(clip);
        }
        let scroll = self.scroll_of(f);
        let off = Point::new(pos.x - scroll.x, pos.y - scroll.y);
        if phase == Phase::Block && self.hit.is_none() && f.as_box().is_some_and(|b| b.role == "table") {
            self.column_backgrounds(f, off);
        }
        self.list(children, off, phase);
        if clip.is_some() {
            self.pop_clip();
        }
        if phase == Phase::Block {
            if let Some(BoxContent::Table(table)) = f.as_box().filter(|b| b.style.visibility == Visibility::Visible).map(|b| &b.content) {
                self.table_lines(table, pos);
            }
        }
    }

    /// Paints the background of a row or of a row group. It shows only behind the cells, and its images have their place in
    /// the rectangle of the part.
    fn part_background(&mut self, f: &Fragment, b: &BoxFrag, pos: Point) {
        if b.role.starts_with("column") || !has_background(&b.style) {
            return;
        }
        let rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        each_cell(f, pos, &mut |cell| self.cell_background(f, b, rect, cell));
    }

    /// Paints the background of the part `f` of a table behind one cell.
    fn cell_background(&mut self, f: &Fragment, b: &BoxFrag, rect: Rect, cell: Rect) {
        if !self.full() {
            self.items.push(DisplayItem::PushClip { rect: cell, radii: Radii::ZERO });
            // A cell with `rowspan` or `colspan` is larger than the part.
            let color = b.style.background_color.resolve(b.style.color);
            if !color.is_transparent() && b.style.background_image.0.iter().all(|i| matches!(i, BgImage::None)) {
                self.items.push(DisplayItem::Rect { rect: cell, color, radii: Radii::ZERO });
            } else {
                self.background(f, b, rect, Radii::ZERO, None);
            }
            self.pop_clip();
        }
    }

    /// Paints the backgrounds of the column groups of a table, then the ones of its columns. Such a background shows behind
    /// the cells that start in the column.
    #[inline(never)]
    fn column_backgrounds(&mut self, f: &Fragment, off: Point) {
        use crate::writing::Mode;
        let Some(table) = f.as_box() else { return };
        let mode = f.flow();
        // The side of a cell at which its first column is.
        let end = (table.style.direction == crate::style::Direction::Rtl) != (mode == Mode::Slr);
        let start = |r: &Rect| {
            let (from, size) = if mode == Mode::Htb { (r.x, r.width) } else { (r.y, r.height) };
            let inside = (size / 2.0).min(0.5);
            if end { from + size - inside } else { from + inside }
        };
        for role in ["column-group", "column"] {
            let columns = f.children.iter().filter_map(|c| c.as_box().map(|b| (c, b))).filter(|(c, b)| b.role == role && has_background(&b.style) && !c.rect.is_empty());
            let mut columns: Vec<(&Fragment, &BoxFrag, Rect)> = columns.map(|(c, b)| (c, b, c.rect.translate(off.x, off.y))).collect();
            if columns.is_empty() {
                continue;
            }
            let from = |r: &Rect| if mode == Mode::Htb { (r.x, r.right()) } else { (r.y, r.bottom()) };
            columns.sort_by(|a, b| from(&a.2).0.total_cmp(&from(&b.2).0));
            each_cell(f, off, &mut |cell| {
                let at = start(&cell);
                let i = columns.partition_point(|c| from(&c.2).0 <= at);
                if let Some((c, b, rect)) = i.checked_sub(1).map(|i| columns[i]).filter(|c| at < from(&c.2).1) {
                    self.cell_background(c, b, rect, cell);
                }
            });
        }
    }

    /// Paints the collapsed borders of a table. They are above the backgrounds of the cells and below the text.
    fn table_lines(&mut self, table: &crate::layout::table::TableBox, pos: Point) {
        for line in table.lines.iter().flatten().filter(|_| self.hit.is_none()) {
            let r = line.rect.translate(pos.x, pos.y);
            // The two sides of a line have one look: `inset` is a ridge, and `outset` is a groove.
            let style = match line.style {
                BorderStyle::Inset => BorderStyle::Ridge,
                BorderStyle::Outset => BorderStyle::Groove,
                style => style,
            };
            let (widths, styles) = if line.vertical {
                (Edges { left: r.width, ..Edges::default() }, [BorderStyle::None, BorderStyle::None, BorderStyle::None, style])
            } else {
                (Edges { top: r.height, ..Edges::default() }, [style, BorderStyle::None, BorderStyle::None, BorderStyle::None])
            };
            self.items.push(DisplayItem::Border { rect: r, widths, colors: [line.color; 4], styles, radii: Radii::ZERO });
        }
    }

    /// Paints children of a box for one phase. `off` is the page position of the origin of the box.
    #[inline(always)] // `children` calls itself through this function for each level of the tree.
    fn list(&mut self, children: &[Fragment], off: Point, phase: Phase) {
        for c in children {
            let o = c.origin();
            let cpos = Point::new(off.x + o.x, off.y + o.y);
            match &c.kind {
                FragKind::Line => {
                    if phase == Phase::Inline {
                        self.inline(c, cpos);
                    }
                }
                FragKind::Text(t) => {
                    if phase == Phase::Inline {
                        self.text(c, t, cpos);
                    }
                }
                FragKind::Box(b) => {
                    if self.facts(b).separate {
                        continue;
                    }
                    if b.style.is_floating() {
                        if phase == Phase::Float {
                            self.context(c, off, false);
                        }
                    } else {
                        if phase == Phase::Block {
                            self.decorations(c, cpos);
                        }
                        self.children(c, cpos, phase);
                        if phase == Phase::Inline {
                            self.outline(c, cpos);
                            self.parts(c, cpos);
                        }
                    }
                }
            }
        }
    }

    /// Paints the content of a line box or of an inline box.
    fn inline(&mut self, f: &Fragment, pos: Point) {
        if crate::guard::stack_low() {
            return;
        }
        for c in &f.children {
            let o = c.origin();
            let cpos = Point::new(pos.x + o.x, pos.y + o.y);
            match &c.kind {
                FragKind::Text(t) => self.text(c, t, cpos),
                FragKind::Line => self.inline(c, cpos),
                FragKind::Box(b) => {
                    if self.facts(b).separate {
                        continue;
                    }
                    if b.inline {
                        self.decorations(c, cpos);
                        self.inline(c, cpos);
                        self.outline(c, cpos);
                    } else {
                        self.context(c, pos, false);
                    }
                }
            }
        }
    }

    fn text(&mut self, f: &Fragment, t: &TextFrag, pos: Point) {
        let style = &t.style;
        if self.hit.is_some() {
            self.region(f, Rect::new(pos.x, pos.y, f.rect.width, f.rect.height), Radii::ZERO, None, style);
            return;
        }
        if style.visibility != Visibility::Visible {
            return;
        }
        let mark = t.node.and_then(|n| self.input.selection.text.get(&(n, t.src.0, t.src.1)));
        // The rectangle of the part of the fragment between two distances from the start of its line: from the
        // left end, from the top end of vertical text, or from the bottom end of text that goes up.
        let (w, h) = (f.rect.width, f.rect.height);
        let part = |a: f32, b: f32| match t.flow {
            TextFlow::Horizontal => Rect::new(pos.x + a.min(b), pos.y, (a - b).abs(), h),
            TextFlow::Upright | TextFlow::Sideways => Rect::new(pos.x, pos.y + a.min(b), w, (a - b).abs()),
            TextFlow::SidewaysLeft => Rect::new(pos.x, pos.y + h - a.max(b), w, (a - b).abs()),
        };
        let lit: &[Segment] = match (self.input.highlights, t.node) {
            (Some(h), Some(n)) => h.text.get(&(n, t.src.0, t.src.1)).map_or(&[], |s| s),
            _ => &[],
        };
        for s in lit {
            for layer in &s.layers {
                let color = layer.style.background_color.resolve(layer.style.color);
                if !color.is_transparent() {
                    self.items.push(DisplayItem::Rect { rect: part(s.from, s.to), color, radii: Radii::ZERO });
                }
            }
        }
        let selected = mark.and_then(|m| m.range).map(|(a, b, background, color)| (part(a, b), background, color));
        if let Some((rect, background, _)) = selected {
            self.items.push(DisplayItem::Rect { rect, color: background, radii: Radii::ZERO });
        }
        if let Some((x, advance, color, shape)) = mark.and_then(|m| m.caret) {
            let at = part(x, x + if matches!(shape, CaretShape::Block | CaretShape::Underscore) { advance } else { 0.0 });
            let rect = match shape {
                CaretShape::Block => at,
                CaretShape::Underscore if t.flow.is_vertical() => Rect::new(at.x, at.y, 1.0, at.height),
                CaretShape::Underscore => Rect::new(at.x, at.bottom() - 1.0, at.width, 1.0),
                _ if t.flow.is_vertical() => Rect::new(at.x, at.y.round(), w, 1.0),
                _ => Rect::new(at.x.round(), at.y, 1.0, h),
            };
            self.items.push(DisplayItem::Rect { rect, color, radii: Radii::ZERO });
        }
        if t.text.is_empty() {
            return;
        }
        // The text of `text-combine-upright` is horizontal in a cell with the width of the font size: a text
        // that is wider has narrow glyphs.
        let combined = style.text_combine_upright == TextCombine::All && style.writing_mode == WritingMode::HorizontalTb && w > style.font_size + 0.01;
        if combined {
            let scale = style.font_size / w;
            self.items.push(DisplayItem::PushTransform { matrix: [scale, 0.0, 0.0, 1.0, pos.x * (1.0 - scale), 0.0] });
        }
        // The first shadow of the list is the top shadow. All shadows are below the text.
        for s in style.text_shadow.iter().rev() {
            self.text_shadow(f, t, pos, s, style.color, None);
        }
        if lit.is_empty() {
            self.text_items(f, t, pos, None);
        } else {
            self.highlighted(f, t, pos, lit, &part);
        }
        // The emphasis marks.
        for c in &f.children {
            if let FragKind::Text(m) = &c.kind {
                let at = Point::new(pos.x + c.rect.x, pos.y + c.rect.y);
                let middle = Point::new(at.x + c.rect.width / 2.0, at.y + c.rect.height / 2.0);
                let on = |s: &&Segment| {
                    let r = part(s.from, s.to);
                    if t.flow.is_vertical() { (r.y..r.bottom()).contains(&middle.y) } else { (r.x..r.right()).contains(&middle.x) }
                };
                match lit.iter().find(on).and_then(Segment::color) {
                    Some(color) => self.text_items(c, m, at, Some(color)),
                    None => self.text(c, m, at),
                }
            }
        }
        if let Some((a, b, color)) = mark.and_then(|m| m.underline) {
            // The same line as under the composition of a text control (`input::text`).
            let r = part(a, b);
            let (from, to) = match t.flow {
                TextFlow::Horizontal => {
                    let y = (pos.y + t.ascent + style.font_size * 0.12).round() + 0.5;
                    (Point::new(r.x, y), Point::new(r.right(), y))
                }
                // The line is at the left side of vertical text.
                _ => (Point::new(pos.x + 0.5, r.y), Point::new(pos.x + 0.5, r.bottom())),
            };
            self.items.push(DisplayItem::Line { from, to, width: 1.0, color, style: BorderStyle::Solid });
        }
        if let Some((rect, background, Some(color))) = selected {
            // The selected part with its color: the text again, only in the rectangle of the part. The host
            // shapes the same string, so the glyphs do not move.
            self.items.push(DisplayItem::PushClip { rect, radii: Radii::ZERO });
            self.items.push(DisplayItem::Rect { rect, color: background, radii: Radii::ZERO });
            self.text_items(f, t, pos, Some(color));
            self.items.push(DisplayItem::PopClip);
        }
        // The matches of the text search are above all other colors.
        if let (Some((marks, active)), Some(n)) = (self.input.finds, t.node) {
            for m in marks.text.get(&(n, t.src.0, t.src.1)).into_iter().flatten() {
                let (background, color) = crate::find::colors(active == Some(m.index), style.inherited.dark);
                let rect = part(m.from, m.to);
                self.items.push(DisplayItem::PushClip { rect, radii: Radii::ZERO });
                self.items.push(DisplayItem::Rect { rect, color: background, radii: Radii::ZERO });
                self.text_items(f, t, pos, Some(color));
                self.items.push(DisplayItem::PopClip);
            }
        }
        if combined {
            self.items.push(DisplayItem::PopTransform);
        }
    }

    /// Paints one shadow of a text fragment. `clip` is the part of the text that has the shadow.
    fn text_shadow(&mut self, f: &Fragment, t: &TextFrag, pos: Point, s: &Shadow, current: Color, clip: Option<Rect>) {
        let color = s.color.resolve(current);
        if color.is_transparent() {
            return;
        }
        let at = Point::new(pos.x + s.x, pos.y + s.y);
        let start = self.items.len();
        if s.blur > 0.0 {
            let bounds = Rect::new(at.x, at.y, f.rect.width, f.rect.height);
            self.items.push(DisplayItem::PushBlur { radius: s.blur, bounds });
        }
        if let Some(r) = clip {
            self.items.push(DisplayItem::PushClip { rect: Rect::new(r.x + s.x, r.y + s.y, r.width, r.height), radii: Radii::ZERO });
        }
        self.text_items(f, t, at, Some(color));
        if clip.is_some() {
            self.items.push(DisplayItem::PopClip);
        }
        if s.blur > 0.0 {
            if self.items.len() == start + 1 {
                self.items.pop();
            } else {
                self.items.push(DisplayItem::PopBlur);
            }
        }
    }

    /// Paints a text fragment with highlighted parts (CSS Pseudo-Elements 4, section 3.7). Each part of the text is drawn
    /// one time, with the color of its top highlight, in a clip: two colors on one edge would mix. `part` gives the
    /// rectangle between two distances on the line.
    fn highlighted(&mut self, f: &Fragment, t: &TextFrag, pos: Point, lit: &[Segment], part: &dyn Fn(f32, f32) -> Rect) {
        // A glyph can be larger than its line.
        let room = t.style.font_size * 2.0;
        let length = if t.flow.is_vertical() { f.rect.height } else { f.rect.width };
        let across = |r: Rect| match t.flow.is_vertical() {
            true => Rect::new(r.x - room, r.y, r.width + room * 2.0, r.height),
            false => Rect::new(r.x, r.y - room, r.width, r.height + room * 2.0),
        };
        let clip = |from: f32, to: f32| {
            let (from, to) = (if from <= 0.0 { -room } else { from }, if to >= length { length + room } else { to });
            across(part(from, to))
        };
        for s in lit {
            for layer in &s.layers {
                for shadow in layer.style.text_shadow.iter().rev() {
                    self.text_shadow(f, t, pos, shadow, layer.style.color, Some(clip(s.from, s.to)));
                }
            }
        }
        // The parts with their colors. Neighbors with one color are one part.
        let mut runs: Vec<(f32, f32, Option<Color>)> = Vec::new();
        let mut add = |from: f32, to: f32, color: Option<Color>| match runs.last_mut() {
            Some(last) if last.2 == color => last.1 = to,
            _ if to > from => runs.push((from, to, color)),
            _ => {}
        };
        let mut at = 0.0;
        for s in lit {
            add(at, s.from, None);
            add(s.from, s.to, s.color());
            at = s.to;
        }
        add(at, length, None);
        let whole = runs.len() == 1;
        for (from, to, color) in runs {
            if !whole {
                self.items.push(DisplayItem::PushClip { rect: clip(from, to), radii: Radii::ZERO });
            }
            self.text_items(f, t, pos, color);
            if !whole {
                self.items.push(DisplayItem::PopClip);
            }
        }
        for s in lit {
            for layer in s.layers.iter().filter(|l| !l.style.decorations.is_empty()) {
                let own = TextFrag { style: layer.style.clone(), ..t.clone() };
                self.items.push(DisplayItem::PushClip { rect: across(part(s.from, s.to)), radii: Radii::ZERO });
                self.text_part(f, &own, pos, None, false);
                self.items.push(DisplayItem::PopClip);
            }
        }
    }

    /// Makes the items of a text fragment and of its decoration lines. A shadow gives its color to all of them.
    fn text_items(&mut self, f: &Fragment, t: &TextFrag, pos: Point, shadow: Option<Color>) {
        self.text_part(f, t, pos, shadow, true);
    }

    /// `text_items`, or only the decoration lines if `glyphs` is false.
    fn text_part(&mut self, f: &Fragment, t: &TextFrag, pos: Point, shadow: Option<Color>, glyphs: bool) {
        let style = &t.style;
        let (w, h) = (f.rect.width, f.rect.height);
        // The origin of the item, and the place of the baseline on the axis across the line.
        let (origin, baseline) = match t.flow {
            TextFlow::Horizontal => (Point::new(pos.x, pos.y + t.ascent), pos.y + t.ascent),
            TextFlow::Sideways => (Point::new(pos.x + w - t.ascent, pos.y), pos.x + w - t.ascent),
            TextFlow::SidewaysLeft => (Point::new(pos.x + t.ascent, pos.y + h), pos.x + t.ascent),
            TextFlow::Upright => (Point::new(pos.x + w / 2.0, pos.y), pos.x + w / 2.0),
        };
        let blank = t.text.chars().all(|c| matches!(c, ' ' | '\t'));
        if blank && style.decorations.is_empty() {
            return;
        }
        let item = DisplayItem::Text {
            origin,
            text: t.text.clone(),
            font: t.font,
            size: style.font_size,
            color: shadow.unwrap_or_else(|| style.glyph_color()),
            letter_spacing: style.letter_spacing + t.spread,
            word_spacing: style.word_spacing + t.justify,
            width: if t.flow.is_vertical() { h } else { w },
            rtl: t.rtl,
            flow: t.flow,
        };
        // The lines under and above the text are below it, and the line through the text is above it.
        let mut lines = decoration::Items::default();
        if !style.decorations.is_empty() {
            let gaps = |band: (f32, f32)| (self.input.ink)(&item, band);
            lines = decoration::items(t, Rect::new(pos.x, pos.y, w, h), baseline, shadow, &gaps);
        }
        self.items.append(&mut lines.below);
        if !blank && glyphs {
            let stroke = (style.inherited.text.stroke_width > 0.0).then(|| item.clone());
            self.items.push(item);
            if let Some(item) = stroke {
                self.text_stroke(&item, style, shadow, Rect::new(pos.x, pos.y, w, h));
            }
        }
        self.items.append(&mut lines.above);
    }

    /// `-webkit-text-stroke`: a line on the outlines of the glyphs, above the glyphs. A host without outlines shows none.
    fn text_stroke(&mut self, item: &DisplayItem, style: &ComputedStyle, shadow: Option<Color>, rect: Rect) {
        use crate::svg::{path::Sub, stroke};
        let width = style.inherited.text.stroke_width;
        let color = shadow.unwrap_or_else(|| style.inherited.text.stroke_color.resolve(style.color));
        if color.is_transparent() {
            return;
        }
        let Some(contours) = (self.input.outline)(item, &mut self.text.points) else { return };
        let closed = |c: Vec<Point>| Sub { pts: c.into_iter().map(|p| (p.x, p.y)).collect(), closed: true };
        let subs: Vec<Sub> = contours.into_iter().filter(|c| !c.is_empty()).map(closed).collect();
        let line = stroke::StrokeStyle { width, cap: stroke::Cap::Butt, join: stroke::Join::Miter, miter_limit: 4.0, dashes: Vec::new(), dash_offset: 0.0 };
        let mut points = Vec::new();
        for polygon in stroke::stroke(&subs, &line, 0.1, &mut self.text.points) {
            crate::shape::join(&mut points, &polygon.into_iter().map(|(x, y)| Point::new(x, y)).collect::<Vec<_>>());
        }
        // Each point of a wide line reaches many rows of the screen: it counts as more points.
        let rows = width.min(self.input.viewport.height).max(0.0) as usize;
        self.text.points = self.text.points.saturating_sub(points.len() * (rows / 64));
        if !points.is_empty() {
            // A glyph can be larger than its line.
            let room = style.font_size * 2.0 + width;
            let rect = Rect::new(rect.x - room, rect.y - room, rect.width + room * 2.0, rect.height + room * 2.0);
            self.items.push(DisplayItem::PushClipPolygon { points, even_odd: false });
            self.items.push(DisplayItem::Rect { rect, color, radii: Radii::ZERO });
            self.items.push(DisplayItem::PopClip);
        }
    }

    fn outline(&mut self, f: &Fragment, pos: Point) {
        let Some(b) = f.as_box() else { return };
        let style = &b.style;
        if self.hit.is_some() {
            return;
        }
        if !style.outline_style.line.is_visible() || style.outline_width <= 0.0 || style.visibility != Visibility::Visible {
            return;
        }
        // The ring of `outline: auto` has its own width, as in Chrome: the middle of its line is on the edge of the box,
        // or one pixel inside of it if the box has a border.
        let ring = style.outline_style.auto;
        let (w, offset) = if ring {
            let border = b.border.top.min(b.border.right).min(b.border.bottom).min(b.border.left) >= 1.0;
            (2.0, style.outline_offset - if border { 2.0 } else { 1.0 })
        } else {
            (style.outline_width, style.outline_offset)
        };
        let grow = w + offset;
        let border_box = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        let rect = Rect::new(pos.x - grow, pos.y - grow, f.rect.width + 2.0 * grow, f.rect.height + 2.0 * grow);
        let color = style.outline_color.resolve(style.color);
        let inner = border_radii(style, &border_box);
        if let Some(edge) = Edge::of(b, border_box, inner) {
            let line = Edge::ring(edge.outer(grow), edge.outer(offset));
            let far = line.0.iter().fold(rect, |r, p| r.union(&Rect::new(p.x, p.y, 0.1, 0.1)));
            self.push_polygon(line);
            self.items.push(DisplayItem::Rect { rect: far, color, radii: Radii::ZERO });
            self.pop_clip();
            return;
        }
        let radii = match inner {
            _ if ring => Radii(inner.0.map(|r| ((r.0 + grow).max(3.0), (r.1 + grow).max(3.0)))),
            _ if inner.is_zero() => Radii::ZERO,
            _ => Radii(inner.0.map(|r| (r.0 + grow, r.1 + grow))),
        };
        self.items.push(DisplayItem::Border {
            rect,
            widths: Edges::new(w, w, w, w),
            colors: [color; 4],
            styles: [style.outline_style.line; 4],
            radii,
        });
    }

    /// Paints the shadows, the background, the borders, and the replaced content of one box.
    fn decorations(&mut self, f: &Fragment, pos: Point) {
        self.box_decorations(f, pos);
        let Some(n) = f.as_box().and_then(|b| b.node).filter(|_| self.hit.is_none()) else { return };
        let rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        if let Some(color) = self.input.selection.pieces.get(&n) {
            self.items.push(DisplayItem::Rect { rect, color: *color, radii: Radii::ZERO });
        }
        if let Some((_, caret, color, shape)) = self.input.selection.caret.filter(|c| c.0 == n) {
            let mut rect = Rect::new((pos.x + caret.x).round(), pos.y + caret.y, caret.width, caret.height);
            if shape == CaretShape::Underscore {
                (rect.y, rect.height) = (rect.bottom() - 1.0, 1.0);
            }
            self.items.push(DisplayItem::Rect { rect, color, radii: Radii::ZERO });
        }
    }

    fn outer_shadows(&mut self, style: &ComputedStyle, rect: Rect, radii: Radii) {
        for s in style.box_shadow.iter().rev().filter(|s| !s.inset) {
            self.items.push(DisplayItem::Shadow {
                rect,
                radii,
                offset: Point::new(s.x, s.y),
                blur: s.blur,
                spread: s.spread,
                color: s.color.resolve(style.color),
                inset: false,
            });
        }
    }

    fn box_decorations(&mut self, f: &Fragment, pos: Point) {
        let Some(b) = f.as_box() else { return };
        let style = &b.style;
        let rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        let radii = border_radii(style, &rect);
        // A hit test needs the polygon only for a point in the box.
        let misses = self.hit.as_ref().is_some_and(|h| h.point().is_none_or(|p| !rect.contains(p.x, p.y)));
        let edge = if misses { None } else { Edge::of(b, rect, radii) }.filter(|_| b.content != BoxContent::Bare);
        let hidden = style.inherited.text.empty_cells == EmptyCells::Hide && style.display == Display::TableCell && style.border_collapse == BorderCollapse::Separate && f.children.is_empty();
        if self.hit.is_some() {
            // The pointer hits a cell or the table, not a row or a column.
            if !hidden && !b.is_part() {
                self.region(f, rect, radii, edge.as_deref(), style);
            }
            edge.iter().for_each(|e| self.count_steps(e));
            return;
        }
        // The background of a row shows also if the row is hidden and a cell in it is visible.
        if b.is_part() && style.visibility != Visibility::Visible {
            self.part_background(f, b, pos);
        }
        if style.visibility != Visibility::Visible || b.role == "viewport" {
            return;
        }
        if hidden {
            return;
        }
        if style.appearance != Appearance::None && self.themed(f, b, rect) {
            return;
        }
        if let BoxContent::Fieldset(legend) = b.content {
            let (own, at) = fieldset_box(f, b, legend);
            if style.background_clip.0.contains(&BgBox::Text) {
                // The box for the paint has no children.
                self.text.fieldset = Some(self.text_shape(f, pos));
            }
            return self.box_decorations(&own, Point::new(pos.x + at.x, pos.y + at.y));
        }
        if let BoxContent::Table(table) = &b.content {
            // The captions are outside of the box that has the border and the background.
            let (grid, own) = (table.grid, if table.lines.is_some() { BoxContent::Bare } else { BoxContent::None });
            let own = Fragment::new_box(grid, BoxFrag { content: own, ..b.clone() });
            return self.box_decorations(&own, Point::new(pos.x + grid.x, pos.y + grid.y));
        }
        if let Some(edge) = edge {
            return self.edge_decorations(f, b, rect, &edge);
        }
        self.outer_shadows(style, rect, radii);
        if b.is_part() {
            self.part_background(f, b, pos);
        } else {
            self.background(f, b, rect, radii, None);
        }
        // The scroll bars are above the background and the inner shadows.
        let border = b.own_border();
        let padding_box = rect.inset(&border);
        for s in style.box_shadow.iter().rev().filter(|s| s.inset) {
            self.items.push(DisplayItem::Shadow {
                rect: padding_box,
                radii: radii.shrink(&border),
                offset: Point::new(s.x, s.y),
                blur: s.blur,
                spread: s.spread,
                color: s.color.resolve(style.color),
                inset: true,
            });
        }
        let bare = b.content == BoxContent::Bare;
        let image = if bare { None } else { self.border_image(b, BoxImageRef::border(&b.style), rect) };
        if !(border.is_zero() || bare) || image.is_some() {
            let gap = match b.content {
                BoxContent::BorderGap(gap) => Some(gap.translate(pos.x, pos.y)),
                _ => None,
            };
            if let Some(gap) = gap {
                let around = image.as_ref().map_or(rect, |i| i.area.union(&rect));
                self.items.push(clip_around(around, gap));
            }
            let c = |v: &CssColor| v.resolve(style.color);
            match image {
                Some(image) => self.paint_border_image(b, image, rect),
                None => self.items.push(DisplayItem::Border {
                    rect,
                    widths: border,
                    colors: [
                        c(&style.border_top_color),
                        c(&style.border_right_color),
                        c(&style.border_bottom_color),
                        c(&style.border_left_color),
                    ],
                    styles: [
                        if border.top > 0.0 { style.border_top_style } else { BorderStyle::None },
                        if border.right > 0.0 { style.border_right_style } else { BorderStyle::None },
                        if border.bottom > 0.0 { style.border_bottom_style } else { BorderStyle::None },
                        if border.left > 0.0 { style.border_left_style } else { BorderStyle::None },
                    ],
                    radii,
                }),
            }
            if gap.is_some() {
                self.items.push(DisplayItem::PopClip);
            }
        }
        self.box_content(f, b, rect, radii);
    }

    /// Paints the rules between the columns and the replaced content of a box.
    fn box_content(&mut self, f: &Fragment, b: &BoxFrag, rect: Rect, radii: Radii) {
        let style = &b.style;
        if style.rules.shows() {
            self.gap_rules(f, b, rect);
        }
        let content_box = rect.inset(&b.border).inset(&b.padding);
        match &b.content {
            BoxContent::None => {
                if let Some(list) = b.node.and_then(|n| self.input.frames.get(&n)).filter(|_| self.hit.is_none()) {
                    // The document of a frame: its display list, moved to the content box and clipped by it.
                    self.items.push(DisplayItem::PushClip { rect: content_box, radii: radii.shrink(&b.border).shrink(&b.padding) });
                    if !list.background.is_transparent() {
                        self.items.push(DisplayItem::Rect { rect: content_box, color: list.background, radii: Radii::default() });
                    }
                    self.items.push(DisplayItem::PushTransform { matrix: [1.0, 0.0, 0.0, 1.0, content_box.x, content_box.y] });
                    // The document of the frame counted these items: this list has a copy.
                    self.full();
                    self.items.extend(list.items.iter().cloned());
                    self.seen = self.items.len();
                    self.items.push(DisplayItem::PopTransform);
                    self.items.push(DisplayItem::PopClip);
                }
            }
            BoxContent::Image(id, density) => {
                let Some((iw, ih)) = (self.input.image_size)(*id) else { return };
                self.replaced_image(*id, (iw as f32, ih as f32), *density / style.used_zoom(), style, content_box, radii.shrink(&b.border).shrink(&b.padding));
            }
            BoxContent::Svg => {
                let drawing = b.node.filter(|_| !content_box.is_empty()).and_then(|n| (self.input.svg)(crate::svg::inline::Source::Element(n), content_box.width, content_box.height));
                if let Some(Some((image, w, h))) = drawing {
                    let source = Rect::new(0.0, 0.0, w as f32, h as f32);
                    self.items.push(DisplayItem::Image { rect: content_box, image, source, radii: Radii::ZERO, sampling: style.image_rendering.sampling() });
                }
            }
            BoxContent::Canvas => {
                if let Some((image, w, h)) = b.node.filter(|_| !content_box.is_empty()).and_then(|n| (self.input.canvas)(n)) {
                    self.replaced_image(image, (w as f32, h as f32), 1.0, style, content_box, radii.shrink(&b.border).shrink(&b.padding));
                }
            }
            BoxContent::BrokenIcon => self.broken_icon(content_box),
            // The theme paints the marks (`themed`).
            BoxContent::Check { .. } | BoxContent::Fieldset(_) | BoxContent::BorderGap(_) | BoxContent::Gaps(_) | BoxContent::Table(_) | BoxContent::Bare => {}
            BoxContent::SelectArrow if style.appearance == Appearance::None => {}
            BoxContent::SelectArrow => self.select_arrow(style, rect),
            BoxContent::Bullet(ty) => {
                let color = style.color;
                let r = rect.width / 2.0;
                let line = 1.0 / style.inherited.pixels;
                match ty {
                    Bullet::Circle => self.items.push(DisplayItem::Border {
                        rect,
                        widths: Edges::new(line, line, line, line),
                        colors: [color; 4],
                        styles: [BorderStyle::Solid; 4],
                        radii: Radii([(r, r); 4]),
                    }),
                    Bullet::Square => self.items.push(DisplayItem::Rect { rect, color, radii: Radii::ZERO }),
                    Bullet::Disc => self.items.push(DisplayItem::Rect { rect, color, radii: Radii([(r, r); 4]) }),
                    Bullet::Open | Bullet::Closed => {
                        self.items.push(DisplayItem::PushClipPolygon { points: disclosure(*ty, style, rect), even_odd: false });
                        self.items.push(DisplayItem::Rect { rect, color, radii: Radii::ZERO });
                        self.items.push(DisplayItem::PopClip);
                    }
                }
            }
        }
    }

    /// The decorations of a box with an `Edge`: polygons clip the items.
    #[inline(never)]
    fn edge_decorations(&mut self, f: &Fragment, b: &BoxFrag, rect: Rect, edge: &Edge) {
        let style = &b.style;
        // The items in a clip can be larger than the box: a shape can go over its box.
        let reach = |p: &Polygon, more: f32| {
            let (mut min, mut max) = (Point::new(rect.x, rect.y), Point::new(rect.right(), rect.bottom()));
            for q in &p.0 {
                (min, max) = (Point::new(min.x.min(q.x), min.y.min(q.y)), Point::new(max.x.max(q.x), max.y.max(q.y)));
            }
            Rect::new(min.x - more, min.y - more, max.x - min.x + 2.0 * more, max.y - min.y + 2.0 * more)
        };
        let around = |r: Rect| {
            let mut points = Vec::new();
            crate::shape::join(&mut points, &[Point::new(r.x, r.y), Point::new(r.right(), r.y), Point::new(r.right(), r.bottom()), Point::new(r.x, r.bottom())]);
            (points, false)
        };
        let fill = |rect: Rect, color: Color| DisplayItem::Rect { rect, color, radii: Radii::ZERO };
        let outer = edge.outer(0.0);
        let shadows = |inset: bool| style.box_shadow.iter().rev().filter(move |s| s.inset == inset);
        for s in shadows(false) {
            // Each shadow has two copies of the polygon: the walk of the fragments asks too late.
            if self.full() {
                return;
            }
            let mut shape = edge.outer(s.spread);
            shape.0.iter_mut().for_each(|p| *p = Point::new(p.x + s.x, p.y + s.y));
            let area = reach(&shape, 2.0 * s.blur + 1.0);
            // The shadow does not show below the box.
            self.push_polygon(Edge::ring(around(area), outer.clone()));
            self.blurred(area, s.blur, shape, fill(area, s.color.resolve(style.color)));
            self.pop_clip();
        }
        self.background(f, b, rect, Radii::ZERO, Some((edge, reach(&outer, 0.0))));
        for s in shadows(true) {
            if self.full() {
                return;
            }
            let mut hole = edge.inner(&Edges::new(s.spread, s.spread, s.spread, s.spread));
            hole.0.iter_mut().for_each(|p| *p = Point::new(p.x + s.x, p.y + s.y));
            let area = reach(&outer, 2.0 * s.blur + s.x.abs().max(s.y.abs()) + 1.0);
            self.push_polygon(edge.inner(&Edges::default()));
            self.blurred(area, s.blur, Edge::ring(around(area), hole), fill(area, s.color.resolve(style.color)));
            self.pop_clip();
        }
        if let Some(image) = self.border_image(b, BoxImageRef::border(&b.style), rect) {
            self.paint_border_image(b, image, rect);
        } else if !b.own_border().is_zero() || !edge.has_sides() {
            let area = reach(&outer, 0.0);
            let sides = [
                (&style.border_top_color, style.border_top_style),
                (&style.border_right_color, style.border_right_style),
                (&style.border_bottom_color, style.border_bottom_style),
                (&style.border_left_color, style.border_left_style),
            ];
            self.push_polygon(edge.border());
            let one = !edge.has_sides() || (1..4).all(|i| sides[i] == sides[0] && edge.width(i) == edge.width(0));
            for (i, (color, line)) in sides.into_iter().enumerate().take(if one { 1 } else { 4 }) {
                if !line.is_visible() {
                    continue;
                }
                if !one {
                    self.push_polygon(edge.side(i));
                }
                let marks = edge.marks(line, edge.width(i));
                let marked = marks.is_some();
                marks.into_iter().for_each(|m| self.push_polygon(m));
                self.items.push(fill(area, color.resolve(style.color)));
                (0..usize::from(marked) + usize::from(!one)).for_each(|_| self.pop_clip());
            }
            self.pop_clip();
        }
        if style.rules.shows() || !matches!(b.content, BoxContent::None) || b.node.is_some_and(|n| self.input.frames.contains_key(&n)) {
            self.push_polygon(edge.inner(&Edges::default()));
            self.box_content(f, b, rect, Radii::ZERO);
            self.pop_clip();
        }
    }

    /// Paints `item` in a polygon with a blur of the edge of the polygon.
    fn blurred(&mut self, bounds: Rect, blur: f32, shape: Polygon, item: DisplayItem) {
        if blur > 0.0 {
            let filters = vec![Filter::Blur(blur / 2.0)];
            self.items.push(DisplayItem::PushEffect { bounds, opacity: 1.0, filters, blend: BlendMode::Normal, backdrop: None, mask: None });
        }
        self.push_polygon(shape);
        self.items.push(item);
        self.pop_clip();
        if blur > 0.0 {
            self.items.push(DisplayItem::PopEffect);
        }
    }

    /// Paints the icon of an image that did not load: a frame with a small picture and a line through it.
    fn broken_icon(&mut self, content: Rect) {
        let gray = Color::rgb(0x8a, 0x8a, 0x8a);
        let frame = Rect::new(content.x + 0.5, content.y + 1.5, 15.0, 13.0);
        self.items.push(DisplayItem::Rect { rect: frame, color: Color::rgb(0xf4, 0xf4, 0xf4), radii: Radii::ZERO });
        self.items.push(DisplayItem::Border {
            rect: frame,
            widths: Edges::new(1.0, 1.0, 1.0, 1.0),
            colors: [gray; 4],
            styles: [BorderStyle::Solid; 4],
            radii: Radii::ZERO,
        });
        let p = |dx: f32, dy: f32| Point::new(frame.x + dx, frame.y + dy);
        // The sun, the hill, and the line that says that the picture is not there.
        self.items.push(DisplayItem::Rect { rect: Rect::new(frame.x + 9.5, frame.y + 3.0, 2.5, 2.5), color: gray, radii: Radii([(1.25, 1.25); 4]) });
        let hill = Color::rgb(0x5f, 0x9e, 0x6e);
        for (from, to, color, width) in [
            (p(2.5, 10.5), p(6.0, 6.0), hill, 1.5),
            (p(6.0, 6.0), p(9.5, 10.5), hill, 1.5),
            (p(2.0, 2.5), p(13.0, 10.5), Color::rgb(0xc6, 0x3b, 0x3b), 1.5),
        ] {
            self.items.push(DisplayItem::Line { from, to, width, color, style: BorderStyle::Solid });
        }
    }

    /// Adds an image item. For an SVG file, the image of the item is the drawing of the file at the size of `rect`.
    fn image_item(&mut self, rect: Rect, id: super::ImageId, source: Rect, radii: Radii, style: &ComputedStyle) {
        if self.hit.is_some() {
            return;
        }
        let (sampling, schemes) = (style.image_rendering.sampling(), style.inherited.color_scheme);
        let drawing = match self.mask {
            Some(color) => crate::svg::inline::Source::Mask(id, color, schemes),
            None => crate::svg::inline::Source::File(id, schemes),
        };
        match (self.input.svg)(drawing, rect.width, rect.height) {
            None => self.items.push(DisplayItem::Image { rect, image: id, source, radii, sampling }),
            // A mask from a decoded image has the pixels of the image.
            Some(Some((image, 0, 0))) => self.items.push(DisplayItem::Image { rect, image, source, radii, sampling }),
            Some(Some((image, w, h))) => {
                let source = Rect::new(0.0, 0.0, w as f32, h as f32);
                self.items.push(DisplayItem::Image { rect, image, source, radii, sampling });
            }
            Some(None) => {}
        }
    }

    /// Paints the image of a replaced box. `pixels` is the size of the image in pixels. The natural size of the
    /// image in CSS pixels is that size divided by `density`.
    fn replaced_image(&mut self, id: super::ImageId, pixels: (f32, f32), density: f32, style: &ComputedStyle, content: Rect, radii: Radii) {
        let (iw, ih) = (pixels.0 / density, pixels.1 / density);
        if !(iw > 0.0 && ih > 0.0) || content.is_empty() {
            return;
        }
        let whole = Rect::new(0.0, 0.0, pixels.0, pixels.1);
        let view = view_box(style, (iw, ih));
        if style.object_fit == ObjectFit::Fill && view.is_none() {
            self.image_item(content, id, whole, radii, style);
            return;
        }
        let dest = object_rect(style, (iw, ih), content);
        // The part of the image outside the content box is not drawn.
        self.push_clip(content, radii);
        match view {
            None => self.image_item(dest, id, whole, Radii::ZERO, style),
            Some(v) => {
                let (x, y) = (dest.width / v.width, dest.height / v.height);
                self.push_clip(dest, Radii::ZERO);
                self.image_item(Rect::new(dest.x - v.x * x, dest.y - v.y * y, iw * x, ih * y), id, whole, Radii::ZERO, style);
                self.pop_clip();
            }
        }
        self.pop_clip();
    }

    /// Paints the background color and the background layers of a box. `rect` is the border box. `edge` has the polygons of a
    /// box with another form than a rounded rectangle, and the rectangle around them.
    fn background(&mut self, f: &Fragment, b: &BoxFrag, rect: Rect, radii: Radii, edge: Option<(&Edge, Rect)>) {
        let style = &b.style;
        // Most boxes have no background. A mask shows in the color of the background.
        if !has_background(style) {
            self.text.fieldset = None;
            return;
        }
        let box_of = |kind: BgBox| layer_box(b, rect, radii, kind);
        let polygon = |kind: BgBox| edge.map(|(e, _)| match kind {
            BgBox::PaddingBox => e.inner(&Edges::default()),
            BgBox::ContentBox => e.inner(&b.padding),
            _ => e.outer(0.0),
        });
        let origin_of = |kind: BgBox| layer_origin(b, rect, kind);
        let layers = style.background_image.0.len();
        // The color is below the images. It has the clip of the last layer.
        let color = style.background_color.resolve(style.color);
        if style.has_mask() && tints(f, style) {
            // An icon: the mask image shows in the color of the background, and no group is necessary.
            if let Some(source) = self.tile(&style.mask_image.0[0]).filter(|_| !rect.is_empty()) {
                self.mask = Some([color.r, color.g, color.b, color.a]);
                let layer = Layer { size: style.mask_size.get(0).clone(), repeat: *style.mask_repeat.get(0), position: [style.mask_position_x.get(0).clone(), style.mask_position_y.get(0).clone()] };
                self.background_layer(source, style, layer, origin_of(BgBox::BorderBox), rect, radii);
                self.mask = None;
            }
            return;
        }
        // `background-blend-mode`: the layers blend with the layers below them, and not with the page.
        let blends = |i: usize| *style.background_blend_mode.get(i) != super::BlendMode::Normal && !matches!(style.background_image.0[i], BgImage::None);
        let group = |blend| DisplayItem::PushEffect { bounds: rect, opacity: 1.0, filters: Vec::new(), blend, backdrop: None, mask: None };
        let isolated = (0..layers).any(blends);
        if isolated {
            self.items.push(group(super::BlendMode::Normal));
        }
        let (clip, clip_radii) = box_of(*style.background_clip.get(layers - 1));
        let is_text = |i: usize| *style.background_clip.get(i) == BgBox::Text;
        let text = match self.text.fieldset.take() {
            Some(text) => text,
            None if (0..layers).any(is_text) => self.text_shape(f, Point::new(rect.x, rect.y)),
            None => None,
        };
        if !color.is_transparent() && is_text(layers - 1) {
            self.text_layer(&text, Some(color), |b| b.items.push(DisplayItem::Rect { rect, color, radii: Radii::ZERO }));
        } else if !color.is_transparent() && !clip.is_empty() {
            match polygon(*style.background_clip.get(layers - 1)).zip(edge) {
                None => self.items.push(DisplayItem::Rect { rect: clip, color, radii: clip_radii }),
                Some((polygon, (_, area))) => {
                    self.push_polygon(polygon);
                    self.items.push(DisplayItem::Rect { rect: area, color, radii: Radii::ZERO });
                    self.pop_clip();
                }
            }
        }
        // The first layer of the list is the top layer.
        for i in (0..layers).rev() {
            // Each layer of a box with an `Edge` has a copy of its polygon.
            if edge.is_some() && self.full() {
                return;
            }
            let Some(source) = self.tile(&style.background_image.0[i]) else { continue };
            let (mut clip, mut clip_radii) = box_of(*style.background_clip.get(i));
            let origin = origin_of(*style.background_origin.get(i));
            // The positioning area: the image has its place and its size in this rectangle.
            let area = match style.background_attachment.get(i) {
                BgAttachment::Scroll => origin,
                // The image does not move when the page scrolls: the area is the viewport.
                BgAttachment::Fixed => Rect::new(0.0, 0.0, self.input.viewport.width, self.input.viewport.height),
                // The image moves with the content of a scroll container.
                BgAttachment::Local => {
                    let scroll = self.scroll_of(f);
                    let range = range_of(f, self.input).unwrap_or_default();
                    if *style.background_clip.get(i) == BgBox::BorderBox {
                        (clip, clip_radii) = box_of(BgBox::PaddingBox);
                    }
                    let max = range.size();
                    Rect::new(origin.x + range.min.x - scroll.x, origin.y - scroll.y, origin.width + max.x, origin.height + max.y)
                }
            };
            if !area.is_empty() && !clip.is_empty() {
                if blends(i) {
                    self.items.push(group(*style.background_blend_mode.get(i)));
                }
                let layer = Layer { size: style.background_size.get(i).clone(), repeat: *style.background_repeat.get(i), position: [style.background_position_x.get(i).clone(), style.background_position_y.get(i).clone()] };
                if is_text(i) {
                    // One color for a host without outlines: the middle between the ends of the gradient. A picture
                    // gives the color of the text, if no color is below it.
                    let one = match source {
                        Tile::Gradient(g) => {
                            let stops = resolve_gradient(g, style, area).stops;
                            stops.first().zip(stops.last()).map(|(a, b)| mix(a.1, b.1, 0.5))
                        }
                        Tile::Image(..) if color.is_transparent() => Some(Color { a: 255, ..style.color }),
                        Tile::Image(..) => None,
                    };
                    self.text_layer(&text, one, |b| b.background_layer(source, style, layer, area, rect, radii));
                } else {
                    let polygon = polygon(*style.background_clip.get(i));
                    let cut = polygon.is_some();
                    polygon.into_iter().for_each(|p| self.push_polygon(p));
                    self.background_layer(source, style, layer, area, clip, clip_radii);
                    if cut {
                        self.pop_clip();
                    }
                }
                if blends(i) {
                    self.items.push(DisplayItem::PopEffect);
                }
            }
        }
        if isolated {
            self.items.push(DisplayItem::PopEffect);
        }
    }

    /// The picture of a layer of a background or of a mask. `None`: the layer shows nothing.
    fn tile<'g>(&self, image: &'g BgImage) -> Option<Tile<'g>> {
        let (image, density) = image.used();
        match image {
            BgImage::Url(url) => (self.input.background)(url).filter(|i| i.width > 0 && i.height > 0).map(|i| Tile::Image(i, density)),
            BgImage::Gradient(g) => Some(Tile::Gradient(g)),
            BgImage::None | BgImage::Set(..) => None,
        }
    }

    /// The mask of a box at `rect` (its border box), or `None` if it has no layer. `bounds` has the items of the box.
    #[inline(never)]
    fn group_mask(&mut self, b: &BoxFrag, owner: Option<NodeId>, rect: Rect, bounds: Rect) -> Option<Box<super::GroupMask>> {
        let style = &b.style;
        let radii = border_radii(style, &rect);
        let edge = Edge::of(b, rect, radii);
        self.full();
        let outer = std::mem::take(&mut self.items);
        self.seen = 0;
        let mut layers = Vec::new();
        for (i, image) in style.mask_image.0.iter().enumerate().rev() {
            // A layer without an image is not there.
            if matches!(image, BgImage::None) {
                continue;
            }
            if self.full() {
                break;
            }
            let composite = *style.mask_composite.get(i);
            if let BgImage::Url(url) = image {
                if url.starts_with('#') {
                    // A `mask` element: its own attributes give its place. The page makes the coverage.
                    let alpha = match style.mask_mode.get(i) {
                        MaskMode::MatchSource => None,
                        mode => Some(*mode == MaskMode::Alpha),
                    };
                    // A layer that names no `mask` element is transparent.
                    let items = self.cover(url, "mask", owner, alpha, rect, bounds, style.used_zoom()).unwrap_or_default();
                    layers.push(super::MaskLayer { items, luminance: false, composite });
                    continue;
                }
            }
            let (clip, clip_radii) = match style.mask_clip.get(i) {
                BgBox::NoClip => (bounds, Radii::ZERO),
                kind => layer_box(b, rect, radii, *kind),
            };
            let area = layer_origin(b, rect, *style.mask_origin.get(i));
            if let Some(source) = self.tile(image).filter(|_| !area.is_empty() && !clip.is_empty()) {
                let layer = Layer { size: style.mask_size.get(i).clone(), repeat: *style.mask_repeat.get(i), position: [style.mask_position_x.get(i).clone(), style.mask_position_y.get(i).clone()] };
                let polygon = edge.as_ref().and_then(|e| match style.mask_clip.get(i) {
                    BgBox::NoClip => None,
                    BgBox::PaddingBox => Some(e.inner(&Edges::default())),
                    BgBox::ContentBox => Some(e.inner(&b.padding)),
                    _ => Some(e.outer(0.0)),
                });
                let cut = polygon.is_some();
                polygon.into_iter().for_each(|p| self.push_polygon(p));
                self.background_layer(source, style, layer, area, clip, clip_radii);
                if cut {
                    self.pop_clip();
                }
            }
            self.full();
            self.seen = 0;
            layers.push(super::MaskLayer {
                items: std::mem::take(&mut self.items),
                luminance: *style.mask_mode.get(i) == MaskMode::Luminance,
                composite,
            });
        }
        self.items = outer;
        self.seen = self.items.len();
        if style.mask_box.source != BgImage::None {
            let items = self.box_image_layer(b, &style.mask_box, rect);
            layers.push(super::MaskLayer { items, luminance: false, composite: MaskComposite::Add });
        }
        (!layers.is_empty()).then(|| Box::new(super::GroupMask { layers }))
    }

    /// The element of a box whose tree has the targets of `filter`, `clip-path`, and `mask`. The box of a pseudo-element has the
    /// element of the pseudo-element.
    #[inline(never)]
    fn owner(&mut self, b: &BoxFrag) -> Option<NodeId> {
        let (s, dom) = (&b.style, self.input.dom);
        // Most boxes name no element, and most pages have one tree.
        let names = || {
            let url = |f: &FilterFn<_>| matches!(f, FilterFn::Url(_));
            s.clip_path.as_ref().is_some_and(|c| matches!(c.form, crate::shape::Form::Url(_))) || s.has_mask() || s.filter.iter().chain(s.backdrop_filter.iter()).any(url)
        };
        if b.node.is_some() || !dom.has_shadow_trees() || !names() {
            return b.node;
        }
        let owners = self.owners.get_or_insert_with(|| {
            let mut owners = HashMap::new();
            for n in dom.composed_descendants(dom.document()) {
                // Each pseudo-element has its own style (`tree::patch_styles`).
                owners.extend(Pseudo::ALL.iter().filter_map(|p| dom.pseudo_style(n, *p)).map(|s| (Rc::as_ptr(s), n)));
            }
            owners
        });
        owners.get(&Rc::as_ptr(s)).copied()
    }

    /// The items of the coverage that a `mask` or a `clipPath` element gives a box, for the area `bounds`. `None`: the
    /// document has no such element, and the box shows without it.
    #[allow(clippy::too_many_arguments)]
    fn cover(&self, url: &str, name: &str, owner: Option<NodeId>, alpha: Option<bool>, rect: Rect, bounds: Rect, zoom: f32) -> Option<Vec<DisplayItem>> {
        use crate::svg::inline::{Cover, Source};
        let element = (self.input.cover)(url.strip_prefix('#')?, name, owner)?;
        let part = [bounds.x - rect.x, bounds.y - rect.y, bounds.width, bounds.height].map(|v| v / zoom);
        let cover = Cover::new(element, alpha, [rect.width / zoom, rect.height / zoom], part);
        let drawing = if bounds.is_empty() { None } else { (self.input.svg)(Source::Cover(cover), bounds.width, bounds.height).flatten() };
        Some(drawing.map_or_else(Vec::new, |(image, w, h)| {
            let source = Rect::new(0.0, 0.0, w as f32, h as f32);
            vec![DisplayItem::Image { rect: bounds, image, source, radii: Radii::ZERO, sampling: super::Sampling::Smooth }]
        }))
    }

    /// Paints a layer in the shape of the text. Without the shape, the text itself shows in the color `one`.
    fn text_layer(&mut self, text: &Option<TextShape>, one: Option<Color>, paint: impl FnOnce(&mut Self)) {
        if self.full() {
            return;
        }
        match (text, one) {
            (Some(TextShape::Polygon(points)), _) => {
                self.items.push(DisplayItem::PushClipPolygon { points: points.clone(), even_odd: false });
                paint(self);
                self.pop_clip();
            }
            (Some(TextShape::Items(items)), Some(one)) => {
                self.items.extend(items.iter().cloned().map(|mut item| {
                    if let DisplayItem::Text { color, .. } | DisplayItem::Line { color, .. } = &mut item {
                        *color = one;
                    }
                    item
                }));
            }
            _ => {}
        }
    }

    /// The text of a box for `background-clip: text`: the text of its descendants in the flow and of its floats.
    /// `None`: there is no text, or the list has no work left for it.
    fn text_shape(&mut self, f: &Fragment, pos: Point) -> Option<TextShape> {
        let painted = std::mem::take(&mut self.items);
        let mut polygon = Vec::new();
        let mut outlines = true;
        // Each entry has the clip of the scroll containers around it.
        let mut work: Vec<(&Fragment, Point, Option<Rect>)> = vec![(f, pos, None)];
        while let Some((f, pos, clip)) = work.pop() {
            if self.text.fragments == 0 {
                break;
            }
            self.text.fragments -= 1;
            let start = self.items.len();
            let mut inner = clip;
            match &f.kind {
                FragKind::Text(t) => {
                    let rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
                    if t.style.visibility == Visibility::Visible && clip.is_none_or(|c| !c.intersect(&rect).is_empty()) {
                        self.text_items(f, t, pos, Some(Color::BLACK));
                    }
                }
                FragKind::Box(b) => {
                    if let Some(items) = b.node.and_then(|n| self.input.controls.get(&n)).filter(|_| b.style.visibility == Visibility::Visible) {
                        let content = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height).inset(&b.border).inset(&b.padding);
                        let text = items.iter().filter(|i| matches!(i, DisplayItem::Text { .. }));
                        self.items.extend(text.map(|i| crate::input::text::translate(i, content.x, content.y)));
                    }
                    if let Some(c) = self.clip_of(f, pos).map(|c| c.rect) {
                        inner = Some(clip.map_or(c, |o| o.intersect(&c)));
                    }
                }
                FragKind::Line => {}
            }
            if outlines && self.items.len() > start {
                let (items, outline, points) = (&self.items[start..], self.input.outline, &mut self.text.points);
                let contours = self.text.contours.entry(f).or_insert_with(|| {
                    let mut all = Vec::new();
                    for item in items {
                        all.extend(outline(item, points)?);
                    }
                    Some(std::rc::Rc::new(all))
                });
                // The copies of the points count too.
                let count = contours.as_ref().map_or(0, |c| c.iter().map(|c| c.len() + 2).sum::<usize>());
                outlines = contours.is_some() && self.text.points > count;
                if let Some(contours) = contours.as_ref().filter(|_| outlines) {
                    self.text.points -= count;
                    super::text_clip::join(&mut polygon, contours);
                }
            }
            let scroll = self.scroll_of(f);
            for c in f.children.iter().rev() {
                // A box with a transform, and a box out of the flow, paint their text apart from this box.
                if c.as_box().is_some_and(|b| matches!(b.style.position, Position::Absolute | Position::Fixed) || (b.style.has_transform() && !b.inline)) {
                    continue;
                }
                let o = c.origin();
                work.push((c, Point::new(pos.x - scroll.x + o.x, pos.y - scroll.y + o.y), inner));
            }
        }
        let items = std::mem::replace(&mut self.items, painted);
        match () {
            _ if items.is_empty() => None,
            _ if outlines => Some(TextShape::Polygon(polygon)),
            _ => Some(TextShape::Items(items)),
        }
    }

    /// Paints the tiles of one background layer. `area` is the positioning area. The tiles show only in `clip`.
    fn background_layer(&mut self, source: Tile, style: &ComputedStyle, layer: Layer, area: Rect, clip: Rect, clip_radii: Radii) {
        // The natural size of an image. A gradient has no natural size and no ratio.
        let natural = match source {
            Tile::Image(info, density) => Some((info.width as f32 / density * style.used_zoom(), info.height as f32 / density * style.used_zoom())),
            Tile::Gradient(_) => None,
        };
        let size = layer.size;
        // An SVG image with a ratio and without a size is as large as the area lets it be.
        let size = match (&size, source) {
            (BgSize::Explicit(sw, sh), Tile::Image(info, _)) if info.ratio_only && sw.is_auto() && sh.is_auto() => BgSize::Contain,
            _ => size,
        };
        let (mut w, mut h) = match (&size, natural) {
            (BgSize::Cover, Some((iw, ih))) => {
                let s = (area.width / iw).max(area.height / ih);
                (iw * s, ih * s)
            }
            (BgSize::Contain, Some((iw, ih))) => {
                let s = (area.width / iw).min(area.height / ih);
                (iw * s, ih * s)
            }
            (BgSize::Cover | BgSize::Contain, None) => (area.width, area.height),
            (BgSize::Explicit(sw, sh), _) => match (sw.resolve(Some(area.width)), sh.resolve(Some(area.height)), natural) {
                (Some(w), Some(h), _) => (w, h),
                (Some(w), None, Some((iw, ih))) => (w, w * ih / iw),
                (None, Some(h), Some((iw, ih))) => (h * iw / ih, h),
                (None, None, Some(n)) => n,
                (Some(w), None, None) => (w, area.height),
                (None, Some(h), None) => (area.width, h),
                (None, None, None) => (area.width, area.height),
            },
        };
        if w < 0.5 || h < 0.5 {
            return;
        }
        let repeat = layer.repeat;
        // `round` changes the size so that a whole number of tiles fills the area. An `auto` size on the other
        // axis keeps the ratio of the image.
        let (auto_w, auto_h) = match size {
            BgSize::Explicit(sw, sh) => (sw.is_auto(), sh.is_auto()),
            _ => (false, false),
        };
        if repeat.x == RepeatMode::Round {
            let fitted = area.width / (area.width / w).round().max(1.0);
            if repeat.y != RepeatMode::Round && auto_h && natural.is_some() {
                h *= fitted / w;
            }
            w = fitted;
        }
        if repeat.y == RepeatMode::Round {
            let fitted = area.height / (area.height / h).round().max(1.0);
            if repeat.x != RepeatMode::Round && auto_w && natural.is_some() {
                w *= fitted / h;
            }
            h = fitted;
        }
        let position = &layer.position;
        let (x0, step_x, mut columns) = tile_axis(repeat.x, area.x, area.width, w, &position[0], clip.x, clip.right());
        let (y0, step_y, mut rows) = tile_axis(repeat.y, area.y, area.height, h, &position[1], clip.y, clip.bottom());
        // A page cannot make a list without a limit with a very small tile.
        const MAX_TILES: usize = 4096;
        columns = columns.min(MAX_TILES);
        rows = rows.min(MAX_TILES / columns.max(1));
        if columns == 0 || rows == 0 {
            return;
        }
        let tile = |column: usize, row: usize| Rect::new(x0 + column as f32 * step_x, y0 + row as f32 * step_y, w, h);
        const NEAR: f32 = 0.01;
        let contains = |outer: &Rect, inner: &Rect| {
            inner.x >= outer.x - NEAR
                && inner.y >= outer.y - NEAR
                && inner.right() <= outer.right() + NEAR
                && inner.bottom() <= outer.bottom() + NEAR
        };
        let first = tile(0, 0);
        let one = columns == 1 && rows == 1;
        if one && contains(&first, &clip) {
            // One tile covers the box: the item has the shape of the box, and no clip is necessary.
            match source {
                Tile::Gradient(g) => {
                    let gradient = resolve_gradient(g, style, first);
                    self.items.push(DisplayItem::Gradient { rect: clip, radii: clip_radii, gradient });
                    return;
                }
                Tile::Image(info, _) if contains(&clip, &first) => {
                    let source = Rect::new(0.0, 0.0, info.width as f32, info.height as f32);
                    self.image_item(first, info.id, source, clip_radii, style);
                    return;
                }
                Tile::Image(..) => {}
            }
        }
        let last = tile(columns - 1, rows - 1);
        let all = Rect::new(first.x, first.y, last.right() - first.x, last.bottom() - first.y);
        if all.intersect(&clip).is_empty() {
            return;
        }
        let clipped = !(clip_radii.is_zero() && contains(&clip, &all));
        if clipped {
            self.push_clip(clip, clip_radii);
        }
        for row in 0..rows {
            if self.full() {
                break;
            }
            for column in 0..columns {
                let rect = tile(column, row);
                match source {
                    Tile::Image(info, _) => {
                        let source = Rect::new(0.0, 0.0, info.width as f32, info.height as f32);
                        self.image_item(rect, info.id, source, Radii::ZERO, style);
                    }
                    Tile::Gradient(g) => {
                        let gradient = resolve_gradient(g, style, rect);
                        self.items.push(DisplayItem::Gradient { rect, radii: Radii::ZERO, gradient });
                    }
                }
            }
        }
        if clipped {
            self.pop_clip();
        }
    }

    /// The border image of a box, or `None` if the box has no image that can show. `rect` is the border box.
    fn border_image<'s>(&self, b: &BoxFrag, parts: BoxImageRef<'s>, rect: Rect) -> Option<BorderImage<'s>> {
        let source = self.tile(parts.source)?;
        // The fragments of an inline box show parts of the image of the full box.
        let (whole, border) = match &b.slice {
            None => (rect, b.own_border()),
            Some(s) => (rect.inset(&Edges::new(-s.outside.top, -s.outside.right, -s.outside.bottom, -s.outside.left)), s.border),
        };
        let border = [border.top, border.right, border.bottom, border.left];
        let outset = |i: usize| match &parts.outset[i] {
            BorderImageEdge::Number(n) => n * border[i],
            BorderImageEdge::Lp(l) => l.px,
            BorderImageEdge::Auto => 0.0,
        };
        let outset = [outset(0), outset(1), outset(2), outset(3)];
        let area = whole.inset(&Edges::new(-outset[0], -outset[1], -outset[2], -outset[3]));
        let size = match source {
            Tile::Image(i, _) if i.ratio_only => {
                let scale = (area.width / i.width as f32).min(area.height / i.height as f32);
                (i.width as f32 * scale, i.height as f32 * scale)
            }
            Tile::Image(i, density) => (i.width as f32 / density, i.height as f32 / density),
            Tile::Gradient(_) => (area.width, area.height),
        };
        let side = |i: usize, horizontal: f32, vertical: f32| if i % 2 == 1 { horizontal } else { vertical };
        let slice = |i: usize| match &parts.slice.edges[i] {
            BorderImageEdge::Number(n) => *n,
            BorderImageEdge::Lp(l) => l.resolve_positive(side(i, size.0, size.1)),
            BorderImageEdge::Auto => 0.0,
        };
        let slices = [slice(0), slice(1), slice(2), slice(3)];
        let width = |i: usize| match &parts.width[i] {
            BorderImageEdge::Number(n) => n * border[i],
            BorderImageEdge::Lp(l) => l.resolve_positive(side(i, area.width, area.height)),
            // The natural size of the slice. Chrome gives a gradient the size of the area, and no border width.
            BorderImageEdge::Auto => slices[i].min(side(i, size.0, size.1)),
        };
        let widths = [width(0), width(1), width(2), width(3)];
        Some(BorderImage { source, area, size, slices, widths, outset, fill: parts.slice.fill, repeat: parts.repeat })
    }

    /// Paints a border image. `rect` is the border box of the fragment.
    fn paint_border_image(&mut self, b: &BoxFrag, image: BorderImage, rect: Rect) {
        let style = &b.style;
        let BorderImage { source, area, size: (iw, ih), slices, widths, outset, fill, repeat } = image;
        let pieces = super::border_image::pieces(area, (iw, ih), slices, widths, fill, repeat);
        if pieces.is_empty() {
            return;
        }
        if let Some(s) = &b.slice {
            // The fragment shows its part, and the area outside of the box only at a side that is not cut.
            let out = |cut: f32, outset: f32| if cut > 0.0 { 0.0 } else { -outset };
            let o = &s.outside;
            let clip = rect.inset(&Edges::new(out(o.top, outset[0]), out(o.right, outset[1]), out(o.bottom, outset[2]), out(o.left, outset[3])));
            self.push_clip(clip, Radii::ZERO);
        }
        match source {
            Tile::Image(info, _) => {
                // The engine draws an SVG file one time, in the size that gives the corners their size. A drawing
                // keeps its ratio, so there is one scale.
                let scale = (0..4).filter(|i| slices[*i] > 0.0).map(|i| widths[i] / slices[i]).fold(0.0, f32::max);
                let scale = if scale > 0.0 && scale.is_finite() { scale } else { 1.0 };
                let (id, w, h) = match (self.input.svg)(crate::svg::inline::Source::File(info.id, style.inherited.color_scheme), iw * scale, ih * scale) {
                    None => (Some(info.id), info.width as f32, info.height as f32),
                    Some(Some((id, w, h))) => (Some(id), w as f32, h as f32),
                    Some(None) => (None, iw, ih),
                };
                let sampling = style.image_rendering.sampling();
                for p in id.iter().flat_map(|id| pieces.iter().map(move |p| (*id, p))) {
                    let (image, piece) = p;
                    let r = piece.source;
                    let source = Rect::new(r.x * w / iw, r.y * h / ih, r.width * w / iw, r.height * h / ih);
                    self.items.push(DisplayItem::Image { rect: piece.dest, image, source, radii: Radii::ZERO, sampling });
                }
            }
            Tile::Gradient(g) => {
                for piece in &pieces {
                    if self.full() {
                        break;
                    }
                    let (from, to) = (piece.source, piece.dest);
                    let (sx, sy) = (to.width / from.width, to.height / from.height);
                    // A part with the size of its region needs no transform.
                    if (sx - 1.0).abs() < 1e-4 && (sy - 1.0).abs() < 1e-4 {
                        let gradient = resolve_gradient(g, style, Rect::new(to.x - from.x, to.y - from.y, iw, ih));
                        self.items.push(DisplayItem::Gradient { rect: to, radii: Radii::ZERO, gradient });
                        continue;
                    }
                    let gradient = resolve_gradient(g, style, Rect::new(0.0, 0.0, iw, ih));
                    self.items.push(DisplayItem::PushTransform { matrix: [sx, 0.0, 0.0, sy, to.x - from.x * sx, to.y - from.y * sy] });
                    self.items.push(DisplayItem::Gradient { rect: from, radii: Radii::ZERO, gradient });
                    self.items.push(DisplayItem::PopTransform);
                }
            }
        }
        if b.slice.is_some() {
            self.pop_clip();
        }
    }
}

/// A border image with its used sizes. The four values are for the top, right, bottom, and left side.
struct BorderImage<'s> {
    source: Tile<'s>,
    /// The border image area: the border box and the outset.
    area: Rect,
    size: (f32, f32),
    /// The distances of the lines from the sides of the image.
    slices: [f32; 4],
    widths: [f32; 4],
    outset: [f32; 4],
    fill: bool,
    repeat: (BorderRepeat, BorderRepeat),
}

/// The values of a border image, or of a mask with the same parts.
#[derive(Clone, Copy)]
struct BoxImageRef<'s> {
    source: &'s BgImage,
    slice: &'s BorderSlice,
    width: &'s [BorderImageEdge; 4],
    outset: &'s [BorderImageEdge; 4],
    repeat: (BorderRepeat, BorderRepeat),
}

impl<'s> BoxImageRef<'s> {
    fn border(style: &'s ComputedStyle) -> Self {
        BoxImageRef { source: &style.border_image_source, slice: &style.border_image_slice, width: &style.border_image_width, outset: &style.border_image_outset, repeat: style.border_image_repeat }
    }
}

/// True if the point is in the polygon.
pub(super) fn polygon_contains(points: &[Point], even_odd: bool, p: Point) -> bool {
    let mut winding = 0i32;
    let mut crossings = 0u32;
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        if (a.y <= p.y) != (b.y <= p.y) {
            let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if x > p.x {
                crossings += 1;
                winding += if b.y > a.y { 1 } else { -1 };
            }
        }
    }
    if even_odd { crossings % 2 == 1 } else { winding != 0 }
}

/// The size, the repeat mode, and the position of one layer of a background or of a mask.
#[derive(Clone)]
struct Layer {
    size: BgSize,
    repeat: BgRepeat,
    position: [LP; 2],
}

/// The image of one background layer.
#[derive(Clone, Copy)]
enum Tile<'g> {
    /// An image and its pixel density.
    Image(ImageInfo, f32),
    Gradient(&'g Gradient),
}

/// The places of the tiles of a background on one axis: the place of the first tile, the distance from one tile
/// to the next, and the number of tiles. The tiles cover the part from `clip_start` to `clip_end`.
fn tile_axis(mode: RepeatMode, area_start: f32, area_length: f32, size: f32, position: &LP, clip_start: f32, clip_end: f32) -> (f32, f32, usize) {
    // A percentage of `background-position` is a part of the space that the image does not use.
    let at = area_start + position.resolve(area_length - size);
    let (base, step) = match mode {
        RepeatMode::NoRepeat => return (at, size, 1),
        RepeatMode::Repeat | RepeatMode::Round => (at, size),
        RepeatMode::Space => {
            // The tiles that fit have equal spaces between them. One tile is at the given position.
            let count = (area_length / size).floor();
            if count < 2.0 {
                return (at, size, 1);
            }
            (area_start, size + (area_length - count * size) / (count - 1.0))
        }
    };
    // A small number keeps a tile that only touches the clip out of the list.
    const NEAR: f32 = 1e-3;
    let first = base - ((base - clip_start) / step - NEAR).ceil() * step;
    let count = ((clip_end - first) / step - NEAR).ceil().max(0.0) as usize;
    (first, step, count)
}

/// The color between two colors: `t` is 0 for `a` and 1 for `b`. The alpha is premultiplied for the calculation.
fn mix(a: Color, b: Color, t: f32) -> Color {
    let (alpha_a, alpha_b) = (f32::from(a.a) / 255.0, f32::from(b.a) / 255.0);
    let alpha = alpha_a + (alpha_b - alpha_a) * t;
    if alpha <= 0.0 {
        return Color::TRANSPARENT;
    }
    let channel = |x: u8, y: u8| {
        let v = f32::from(x) * alpha_a * (1.0 - t) + f32::from(y) * alpha_b * t;
        (v / alpha).round().clamp(0.0, 255.0) as u8
    };
    Color::rgba(channel(a.r, b.r), channel(a.g, b.g), channel(a.b, b.b), (alpha * 255.0).round() as u8)
}

/// The part of an image that `object-view-box` selects, for an image with this natural size. An empty part has no effect.
pub(crate) fn view_box(style: &ComputedStyle, size: (f32, f32)) -> Option<Rect> {
    let shape = style.object_view_box.as_ref()?;
    match shape.form.outline(Rect::new(0.0, 0.0, size.0, size.1), Radii::ZERO, None) {
        Outline::Rounded(r, _) if !r.is_empty() => Some(r),
        _ => None,
    }
}

/// The rectangle of the image of a replaced box, or of the part of `object-view-box` (`object-fit`, `object-position`).
pub(crate) fn object_rect(style: &ComputedStyle, size: (f32, f32), content: Rect) -> Rect {
    let (iw, ih) = view_box(style, size).map_or(size, |v| (v.width, v.height));
    let scale = match style.object_fit {
        ObjectFit::Fill => return content,
        ObjectFit::Contain => (content.width / iw).min(content.height / ih),
        ObjectFit::Cover => (content.width / iw).max(content.height / ih),
        ObjectFit::None => 1.0,
        ObjectFit::ScaleDown => (content.width / iw).min(content.height / ih).min(1.0),
    };
    let (w, h) = (iw * scale, ih * scale);
    // `object-position`: a percentage is a part of the space that the image does not use.
    let [px, py] = &style.object_position;
    Rect::new(content.x + px.resolve(content.width - w), content.y + py.resolve(content.height - h), w, h)
}

/// The rows of a gradient with an alpha above a threshold, in the box `rect` (`FloatShape::of_rows`). `work` is the number of
/// points that the caller can read. `None`: there was no work for all rows.
pub(crate) fn gradient_rows(g: &Gradient, style: &ComputedStyle, rect: Rect, work: &mut usize) -> Option<Vec<[f32; 4]>> {
    if rect.is_empty() {
        return Some(Vec::new());
    }
    let gradient = resolve_gradient(g, style, rect);
    let limit = crate::shape::alpha_limit(style.shape_image_threshold);
    let (columns, count) = (rect.width.ceil() as usize, rect.height.ceil() as usize);
    let mut rows = Vec::new();
    for y in 0..count {
        let inside = |x: &usize| {
            let p = Point::new(rect.x + *x as f32 + 0.5, rect.y + y as f32 + 0.5);
            gradient.alpha_at(p).round() > f32::from(limit)
        };
        // Two stops near each other need more than one step for each point.
        let cost = (columns + 1) * (1 + gradient.stops.len() / 8);
        *work = work.checked_sub(cost)?;
        let Some(first) = (0..columns).find(inside) else { continue };
        let end = (first..columns).rev().find(inside).map_or(first, |x| x + 1);
        let top = rect.y + y as f32;
        rows.push([top, top + 1.0, rect.x + first as f32, (rect.x + end as f32).min(rect.right())]);
    }
    Some(rows)
}

/// Changes a gradient of a style to the gradient of a display item. `rect` is the rectangle of the image
/// (one tile of the background).
fn resolve_gradient(g: &Gradient, style: &ComputedStyle, rect: Rect) -> super::Gradient {
    let (w, h) = (rect.width, rect.height);
    let (em, zoom) = (style.rem(), style.used_zoom());
    let ctx = crate::css::values::Ctx::new(em, em, 0.0, 0.0);
    // A length of the gradient. A percentage is a fraction of `base`, which has the zoom already.
    let to_px = |l: &crate::css::values::Len, base: f32| l.to_px(&ctx, base / zoom) * zoom;
    let center = |at: &[crate::css::values::Len; 2]| Point::new(rect.x + to_px(&at[0], w), rect.y + to_px(&at[1], h));
    // The shape, and the length that is the base of a stop position with a length.
    let (shape, length) = match &g.kind {
        GradientKind::Linear(angle) => {
            // The direction as a unit vector. An angle of 0 points up and grows clockwise.
            let (dx, dy) = match *angle {
                GradientAngle::Degrees(deg) => {
                    // A multiple of 90 degrees gives a line that is exactly horizontal or vertical.
                    let exact = |v: f32| if v.abs() < 1e-6 { 0.0 } else { v };
                    let (s, c) = deg.to_radians().sin_cos();
                    (exact(s), -exact(c))
                }
                GradientAngle::Corner(x, y) => {
                    // The line goes to the corner so that the middle color line joins the two other corners.
                    let (vx, vy) = (x * h, y * w);
                    let len = (vx * vx + vy * vy).sqrt();
                    if len == 0.0 {
                        (0.0, 1.0)
                    } else if x == 0.0 || y == 0.0 {
                        (x, y)
                    } else {
                        (vx / len, vy / len)
                    }
                }
            };
            let length = (w * dx).abs() + (h * dy).abs();
            let middle = Point::new(rect.x + w / 2.0, rect.y + h / 2.0);
            let start = Point::new(middle.x - dx * length / 2.0, middle.y - dy * length / 2.0);
            let end = Point::new(middle.x + dx * length / 2.0, middle.y + dy * length / 2.0);
            (GradientShape::Linear { start, end }, length)
        }
        GradientKind::Radial { ellipse, size, at } => {
            let c = center(at);
            // The distances from the center to the nearest and to the farthest side on each axis.
            let (left, right) = ((c.x - rect.x).abs(), (rect.right() - c.x).abs());
            let (top, bottom) = ((c.y - rect.y).abs(), (rect.bottom() - c.y).abs());
            let (near_x, far_x, near_y, far_y) = (left.min(right), left.max(right), top.min(bottom), top.max(bottom));
            let circle = |r: f32| (r, r);
            let (rx, ry) = match (size, *ellipse) {
                (RadialSize::Circle(r), _) => circle(to_px(r, 0.0)),
                (RadialSize::Ellipse(a, b), _) => (to_px(a, w), to_px(b, h)),
                (RadialSize::ClosestSide, true) => (near_x, near_y),
                (RadialSize::FarthestSide, true) => (far_x, far_y),
                // The ellipse through a corner has the ratio of the ellipse that touches the sides.
                (RadialSize::ClosestCorner, true) => (near_x * std::f32::consts::SQRT_2, near_y * std::f32::consts::SQRT_2),
                (RadialSize::FarthestCorner, true) => (far_x * std::f32::consts::SQRT_2, far_y * std::f32::consts::SQRT_2),
                (RadialSize::ClosestSide, false) => circle(near_x.min(near_y)),
                (RadialSize::FarthestSide, false) => circle(far_x.max(far_y)),
                (RadialSize::ClosestCorner, false) => circle(near_x.hypot(near_y)),
                (RadialSize::FarthestCorner, false) => circle(far_x.hypot(far_y)),
            };
            // A shape without a size shows only the last color. A very small shape gives the same picture.
            let (rx, ry) = (rx.max(0.01), ry.max(0.01));
            (GradientShape::Radial { center: c, radius_x: rx, radius_y: ry }, rx)
        }
        GradientKind::Conic { from, at } => (GradientShape::Conic { center: center(at), angle: *from }, 1.0),
        GradientKind::Points { from, to, radii } => return point_gradient(g, style, center(from), center(to), radii.map(|r| r.map(|v| v * zoom))),
    };

    // The positions as parts of the length. An item without a color is a color hint.
    let part = |l: &crate::css::values::Len| if length > 0.0 { to_px(l, length) / length } else { 0.0 };
    let mut items: Vec<(Option<Color>, Option<f32>)> = g
        .stops
        .iter()
        .map(|s| match s {
            GradientStop::Color(c, p) => (Some(c.resolve(style.color)), p.as_ref().map(part)),
            GradientStop::Hint(p) => (None, Some(part(p))),
        })
        .collect();
    // The display list has sRGB gradients. In another color space, some stops between two stops give the colors.
    let colors: Vec<&CssColor> = g.stops.iter().filter_map(|s| if let GradientStop::Color(c, _) = s { Some(c) } else { None }).collect();
    let method = g.method.unwrap_or(if colors.iter().all(|c| c.is_legacy()) { Interpolation::SRGB } else { Interpolation::OKLAB });
    let n = items.len();
    if items[0].1.is_none() {
        items[0].1 = Some(0.0);
    }
    if items[n - 1].1.is_none() {
        items[n - 1].1 = Some(1.0);
    }
    // A stop cannot be before the stop that precedes it. A stop without a position is spaced between its neighbors.
    let mut max = f32::NEG_INFINITY;
    for p in items.iter_mut().filter_map(|i| i.1.as_mut()) {
        *p = p.max(max);
        max = *p;
    }
    let mut i = 0;
    while i < n {
        if items[i].1.is_none() {
            let before = items[i - 1].1.unwrap_or(0.0);
            let mut j = i;
            while items[j].1.is_none() {
                j += 1;
            }
            let after = items[j].1.unwrap_or(1.0);
            for (k, item) in items[i..j].iter_mut().enumerate() {
                item.1 = Some(before + (after - before) * (k + 1) as f32 / (j - i + 1) as f32);
            }
            i = j;
        }
        i += 1;
    }
    let mut stops: Vec<(f32, Color)> = Vec::with_capacity(n);
    for i in 0..n {
        let p = items[i].1.unwrap_or(0.0);
        if let Some(color) = items[i].0 {
            stops.push((p, color));
            continue;
        }
        // A color hint: the color is the middle of the two colors at the hint. The curve between the two stops
        // is `t ^ (log 0.5 / log hint)`. Seven stops on the curve replace the hint.
        if i == 0 || i + 1 >= n {
            continue;
        }
        let ((Some(a), Some(pa)), (Some(b), Some(pb))) = (items[i - 1], items[i + 1]) else { continue };
        let span = pb - pa;
        if span <= 0.0 {
            continue;
        }
        let hint = (p - pa) / span;
        if hint <= 0.0 {
            stops.push((pa, b));
        } else if hint >= 1.0 {
            stops.push((pb, a));
        } else {
            let exponent = 0.5f32.ln() / hint.ln();
            for k in 1..8 {
                let t = k as f32 / 8.0;
                stops.push((pa + span * t, mix(a, b, t.powf(exponent))));
            }
        }
    }
    if let [only] = stops[..] {
        stops.push(only);
    }
    if method != Interpolation::SRGB && colors.len() > 1 {
        stops = interpolated_stops(g, &items, &colors, method, style.color);
    }
    super::Gradient { shape, stops, repeating: g.repeating }
}

/// The gradient of `-webkit-gradient()`. The display list has circles with one center only: the two circles get the center of
/// the second one.
fn point_gradient(g: &Gradient, style: &ComputedStyle, from: Point, to: Point, radii: Option<[f32; 2]>) -> super::Gradient {
    let mut stops: Vec<(f32, Color)> = Vec::with_capacity(g.stops.len() + 1);
    for stop in &g.stops {
        let GradientStop::Color(color, position) = stop else { continue };
        let at = match position {
            None => 0.0,
            Some(crate::css::values::Len::Pct(v) | crate::css::values::Len::Px(v)) => *v,
            Some(_) => continue,
        };
        stops.push((at, color.resolve(style.color)));
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let same = (from.x - to.x).abs() < 1e-4 && (from.y - to.y).abs() < 1e-4;
    let (first, last) = radii.map_or((0.0, 1.0), |[a, b]| (a, b));
    if stops.is_empty() || (same && (radii.is_none() || first == last)) {
        stops = vec![(0.0, Color::TRANSPARENT); 2];
    }
    let shape = match radii {
        None => GradientShape::Linear { start: from, end: if same { Point::new(to.x + 1.0, to.y) } else { to } },
        Some(_) => {
            // The position 0 is on the first circle, and 1 is on the second one.
            let outer = first.max(last).max(0.01);
            for s in &mut stops {
                s.0 = (first + (last - first) * s.0) / outer;
            }
            if last < first {
                stops.reverse();
            }
            GradientShape::Radial { center: to, radius_x: outer, radius_y: outer }
        }
    };
    if let [only] = stops[..] {
        stops.push(only);
    }
    super::Gradient { shape, stops, repeating: false }
}

/// The stops of a gradient in a color space that is not sRGB. `items` has the place of each item of the gradient.
fn interpolated_stops(g: &Gradient, items: &[(Option<Color>, Option<f32>)], colors: &[&CssColor], method: Interpolation, current: Color) -> Vec<(f32, Color)> {
    // A host reads the stops for each pixel: a gradient with many stops has small parts already.
    let parts = (8192 / colors.len()).clamp(1, 16);
    let mut out = Vec::new();
    let mut next = 0;
    let mut last: Option<(f32, usize)> = None;
    let mut hint = None;
    for (stop, item) in g.stops.iter().zip(items) {
        let place = item.1.unwrap_or(0.0);
        if matches!(stop, GradientStop::Hint(_)) {
            hint = Some(place);
            continue;
        }
        if let Some((from, k)) = last {
            let (a, b) = (colors[k].absolute(current), colors[next].absolute(current));
            let span = place - from;
            let middle = hint.take().map_or(0.5, |h| if span > 0.0 { ((h - from) / span).clamp(0.001, 0.999) } else { 0.5 });
            let exponent = 0.5f32.ln() / middle.ln();
            for i in 1..if span > 0.0 && a != b || method.goes_around() { parts } else { 1 } {
                let t = i as f32 / parts as f32;
                out.push((from + span * t, method.mix(a, b, f64::from(t.powf(exponent))).to_color()));
            }
        }
        out.push((place, colors[next].resolve(current)));
        last = Some((place, next));
        next += 1;
    }
    out
}
