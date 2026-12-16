//! CSS Anchor Positioning: the place of an absolutely positioned box beside its anchor.
//!
//! An anchor is a fragment in the containing block of the box. The layout of the containing block is complete when the
//! positioned boxes get their places (`LayoutCx::resolve_abs`), so the index of the anchors (`Index`) comes from its
//! fragments. The calculations are in physical coordinates that are relative to the fragment of the containing block.
//!
//! The box tries its position options in order: its own style, then the items of `position-try-fallbacks`. Each option
//! is a copy of the box with another style (`Alts`), because the layout keeps its results for the address of a box.
//!
//! The box follows the scroll containers between it and its default anchor without a layout: `layout::sticky` moves the
//! fragment (`AnchorFrag`). The scroll offsets at the time when the option was selected stay in `AnchorState`.

use super::flip;
use super::fragment::{BoxFrag, Fragment};
use super::tree::{BoxKind, LayoutBox};
use super::{meter, AbsPending, LayoutCx};
use crate::css::math::{AnchorDim, AnchorFn, AnchorPart, AnchorSide};
use crate::dom::NodeId;
use crate::geom::{Point, Rect, Size as GSize};
use crate::matrix::Matrix4;
use crate::style::{
    apply_tactics, starts_low, AlignSelf, AnchorPlace, ComputedStyle, Direction, Flows, JustifySelf, Position, PositionAnchor, PositionVisibility, ScopeLink, Sides, Size,
    TryItem, TryList, TryOrder, MAX_TRIES,
};
use crate::writing::{logical_style, Mode};
use std::cell::{Cell, OnceCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The work of one layout to find anchors: each fragment, each name of an anchor, and each lookup of a name. After it, a
/// box finds no anchor.
const MAX_WALK: usize = 1 << 20;
/// The fragments that the position options of one layout make. After them, a box has only its first option.
const MAX_OPTIONS: usize = 1 << 20;
/// The scroll containers and the moving boxes between an anchor and a box that count.
const MAX_STEPS: usize = 64;

/// What the layout gets from the page.
pub struct AnchorInput<'a> {
    /// The scroll offset of the viewport.
    pub scroll: Point,
    pub scroll_of: &'a dyn Fn(NodeId) -> Point,
    /// What the last layout selected.
    pub states: &'a States,
    pub sources: Sources,
}

/// The popovers with the element that opened each one: their implicit anchors.
#[derive(Default)]
pub struct Sources {
    of: HashMap<NodeId, NodeId>,
    all: HashSet<NodeId>,
}

impl Sources {
    /// `list` has each popover and its source.
    pub fn new(list: Vec<(NodeId, NodeId)>) -> Sources {
        Sources { all: list.iter().map(|e| e.1).collect(), of: list.into_iter().collect() }
    }
}

/// What a layout keeps for the next one: for each element with an anchor, its option and its scroll offsets.
pub type States = HashMap<NodeId, Rc<AnchorState>>;

/// The option of a box, and the scroll offsets at the time when the layout selected it ("remembered scroll offset").
#[derive(Debug)]
pub struct AnchorState {
    /// The item of `position-try-fallbacks`. `None`: the style of the box itself.
    choice: Option<usize>,
    tries: TryList,
    order: TryOrder,
    offsets: Offsets,
    /// The offsets that do not move the box: the ones of the other anchors that its functions name.
    others: Offsets,
    /// The style of the option with a length for each anchor function, for `getComputedStyle`. `None`: the style of
    /// the box itself.
    pub(crate) style: Option<Rc<ComputedStyle>>,
}

/// The scroll offsets of the scroll containers between a box and its anchors.
#[derive(Clone, Debug, Default, PartialEq)]
struct Offsets {
    page: Option<Point>,
    list: Vec<(NodeId, Point)>,
}

/// One thing that moves an anchor, but not the box that has the anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Link {
    /// The viewport scrolls the anchor (-1), or it scrolls the box (1).
    Page(f32),
    Scroll(NodeId),
    /// A sticky box or a box with an anchor.
    Moved(NodeId),
    Clip,
}

/// A `Link` with the rectangle that clips the anchor. A list starts at the nearest one.
#[derive(Clone, Copy, Debug)]
struct Step {
    link: Link,
    clip: Option<Rect>,
}

struct StepList {
    step: Step,
    up: Option<Rc<StepList>>,
    depth: usize,
}

type Steps = Option<Rc<StepList>>;

fn push(up: &Steps, link: Link, clip: Option<Rect>) -> Steps {
    let depth = up.as_ref().map_or(0, |u| u.depth) + 1;
    if depth > MAX_STEPS {
        return up.clone();
    }
    Some(Rc::new(StepList { step: Step { link, clip }, up: up.clone(), depth }))
}

/// What a fragment with an anchor has. The coordinates are physical, relative to the fragment of the containing block.
#[derive(Clone, Debug)]
pub struct AnchorFrag {
    /// The default anchor, without a scroll offset.
    anchor: Option<Rect>,
    steps: Rc<[Step]>,
    /// The sum of the steps that the layout counted.
    remembered: Point,
    /// The axes on which the box follows its default anchor.
    axes: [bool; 2],
    /// For a box with options: the offsets of the box for which its option fits, as left, right, top, and bottom limits.
    range: Option<[f32; 4]>,
    /// The offset of the box at the layout.
    laid: Point,
    overflows: bool,
    visibility: PositionVisibility,
    state: Rc<AnchorState>,
    hidden: Cell<bool>,
}

impl AnchorFrag {
    /// The bytes of the block.
    fn bytes(&self) -> usize {
        std::mem::size_of::<AnchorFrag>() + self.steps.len() * std::mem::size_of::<Step>() + std::mem::size_of::<AnchorState>()
            + (self.state.offsets.list.len() + self.state.others.list.len()) * std::mem::size_of::<(NodeId, Point)>()
            + meter::STYLE
    }
}

/// How a box moves after the layout: `position: sticky`, and the anchor of a positioned box.
#[derive(Clone, Debug, Default)]
pub struct Moves {
    offset: Cell<Point>,
    pub anchor: Option<Box<AnchorFrag>>,
}

impl Moves {
    pub fn get(&self) -> Point {
        self.offset.get()
    }

    pub fn set(&self, offset: Point) {
        self.offset.set(offset);
    }

    /// True if `position-visibility` hides the box.
    pub fn is_hidden(&self) -> bool {
        self.anchor.as_ref().is_some_and(|a| a.hidden.get())
    }

    pub(super) fn bytes(&self) -> usize {
        self.anchor.as_ref().map_or(0, |a| a.bytes())
    }
}

/// The offsets of the boxes that move, for `layout::sticky`.
pub(super) struct Moving<'a> {
    pub scroll: Point,
    pub scroll_of: &'a dyn Fn(NodeId) -> Point,
    /// The sticky boxes and the boxes with an anchor, and if each one is hidden.
    pub moved: HashMap<NodeId, (Point, bool)>,
    /// True while no frame showed the options: then each scroll selects them again.
    pub fresh: bool,
    /// True if a layout must select an option again, because the one of now does not fit at its offset.
    pub misfit: bool,
}

impl Moving<'_> {
    fn step(&self, link: Link) -> (Point, bool) {
        match link {
            Link::Page(sign) => (Point::new(self.scroll.x * sign, self.scroll.y * sign), false),
            Link::Scroll(n) => {
                let p = (self.scroll_of)(n);
                (Point::new(-p.x, -p.y), false)
            }
            Link::Moved(n) => self.moved.get(&n).copied().unwrap_or_default(),
            Link::Clip => Default::default(),
        }
    }

    /// The offset of a box with an anchor. The function also decides if the box shows.
    pub(super) fn offset(&mut self, a: &AnchorFrag) -> Point {
        let mut sum = Point::default();
        let mut hidden = a.visibility.overflow && a.overflows;
        let mut rect = a.anchor;
        for step in a.steps.iter() {
            let (by, gone) = self.step(step.link);
            hidden |= gone && a.visibility.anchor;
            sum = Point::new(sum.x + by.x, sum.y + by.y);
            rect = rect.map(|r| r.translate(by.x, by.y));
            if let (Some(r), Some(c), true) = (rect, step.clip, a.visibility.anchor) {
                let inside = r.intersect(&c);
                hidden |= (inside.width <= 0.0 && r.width > 0.0) || (inside.height <= 0.0 && r.height > 0.0);
                rect = Some(inside);
            }
        }
        a.hidden.set(hidden);
        let on = |axis: usize, v: f32| if a.axes[axis] { v } else { 0.0 };
        let d = Point::new(on(0, sum.x - a.remembered.x), on(1, sum.y - a.remembered.y));
        if let Some([left, right, top, bottom]) = a.range.filter(|_| d != a.laid) {
            self.misfit |= self.fresh || !(d.x >= left && d.x <= right && d.y >= top && d.y <= bottom);
        }
        d
    }
}

/// The states of the boxes of a fragment tree.
pub fn states(root: &Fragment) -> States {
    let mut all = States::new();
    fn walk(f: &Fragment, all: &mut States) {
        if crate::guard::stack_low() {
            return;
        }
        if let Some(b) = f.as_box() {
            if let (Some(n), Some(a)) = (b.node, &b.sticky.anchor) {
                all.insert(n, a.state.clone());
            }
        }
        for c in &f.children {
            walk(c, all);
        }
    }
    if crate::css::math::has_anchor_functions() {
        walk(root, &mut all);
    }
    all
}

/// The boxes that the layout makes for the position options. The list only grows, so each box keeps its address.
#[derive(Default)]
pub struct Alts(OnceCell<(LayoutBox, Box<Alts>)>);

impl Drop for Alts {
    /// Frees the list with a loop, not with recursion.
    fn drop(&mut self) {
        let mut next = self.0.take();
        while let Some((b, mut rest)) = next {
            drop(b);
            meter::sub(meter::STYLE);
            next = rest.0.take();
        }
    }
}

/// True for a box that this module places.
pub(super) fn is_anchored(b: &LayoutBox) -> bool {
    let s = &b.style;
    if !s.is_out_of_flow() || !crate::css::math::has_anchor_functions() {
        return false;
    }
    let a = &s.anchor;
    (s.has_anchor_properties() && (matches!(a.anchor, PositionAnchor::Auto | PositionAnchor::Name(_)) || !a.area.is_none() || !a.tries.0.is_empty()))
        || s.align_self == AlignSelf::AnchorCenter
        || s.justify_self == JustifySelf::AnchorCenter
        || s.has_anchor_lengths()
}

/// The place of the margin box on one axis, if the two insets of the axis have a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Align {
    /// The rules of CSS 2.2: a box with the size `auto` fills the space.
    Fill,
    /// At the left side or at the top side.
    Low,
    High,
    Center,
    /// The center of the box is at this distance from the start of the containing block, if the box has room.
    At(f32),
}

impl Align {
    /// The place of the margin box with the size `size` in `lo..hi`. A box without room stays in `limit`, and
    /// `high_first` selects the side that wins if it has no room there.
    pub(super) fn place(self, (lo, hi): (f32, f32), size: f32, limit: (f32, f32), high_first: bool) -> f32 {
        let at = match self {
            Align::Fill | Align::Low => lo,
            Align::High => hi - size,
            Align::Center => (lo + hi - size) / 2.0,
            Align::At(c) => c - size / 2.0,
        };
        let within = |(lo, hi): (f32, f32)| if high_first { at.max(lo).min(hi - size) } else { at.min(hi - size).max(lo) };
        match self {
            _ if size > hi - lo + 0.01 => within((lo.min(limit.0), hi.max(limit.1))),
            Align::At(_) => within((lo, hi)),
            _ => at,
        }
    }
}

/// How `LayoutCx::layout_absolute` places a box in its containing block.
#[derive(Clone, Copy)]
pub(super) struct Placement {
    /// The horizontal axis and the vertical axis.
    pub align: [Align; 2],
    /// The rectangle that an aligned box does not leave.
    pub limit: Rect,
}

/// An alignment on a physical axis before the anchor is known.
#[derive(Clone, Copy, PartialEq)]
enum Wish {
    Normal,
    Stretch,
    Low,
    High,
    Center,
    Anchor,
}

/// The self-alignment of a box on its physical axes. `style` has the physical properties.
fn wishes(style: &ComputedStyle, flows: Flows) -> [Wish; 2] {
    let side = |low: bool| if low { Wish::Low } else { Wish::High };
    [0, 1].map(|axis| {
        let start = |flow| side(starts_low(axis, flow));
        let end = |flow| side(!starts_low(axis, flow));
        let inline = (axis == 0) != flows.outer.0.is_vertical();
        if inline {
            use JustifySelf as J;
            match style.justify_self {
                J::Auto | J::Normal => Wish::Normal,
                J::Stretch => Wish::Stretch,
                J::Start | J::FlexStart | J::Baseline => start(flows.outer),
                J::End | J::FlexEnd => end(flows.outer),
                J::SelfStart => start(flows.own),
                J::SelfEnd => end(flows.own),
                J::Left => Wish::Low,
                J::Right => Wish::High,
                J::Center => Wish::Center,
                J::AnchorCenter => Wish::Anchor,
            }
        } else {
            use AlignSelf as A;
            match style.align_self {
                A::Auto | A::Normal => Wish::Normal,
                A::Stretch => Wish::Stretch,
                A::Start | A::FlexStart | A::Baseline => start(flows.outer),
                A::End | A::FlexEnd => end(flows.outer),
                A::SelfStart => start(flows.own),
                A::SelfEnd => end(flows.own),
                A::Center => Wish::Center,
                A::AnchorCenter => Wish::Anchor,
            }
        }
    })
}

/// The alignments in the logical space of `own`. `center` is the center of the anchor in that space, relative to the
/// containing block.
fn align_in(wishes: [Wish; 2], own: Mode, center: Option<Point>) -> [Align; 2] {
    let mut out = [Align::Fill; 2];
    for (axis, wish) in wishes.into_iter().enumerate() {
        let to = if own.is_vertical() { 1 - axis } else { axis };
        out[to] = match wish {
            Wish::Normal | Wish::Stretch => Align::Fill,
            Wish::Center => Align::Center,
            Wish::Anchor => center.map_or(Align::Center, |c| Align::At(if to == 0 { c.x } else { c.y })),
            Wish::Low | Wish::High => {
                // The side top, right, bottom, or left.
                let side = [[3, 1], [0, 2]][axis][usize::from(wish == Wish::High)];
                let mut marks = [false; 4];
                marks[side] = true;
                let marks = own.sides_in(marks);
                if marks[0] || marks[3] { Align::Low } else { Align::High }
            }
        };
    }
    out
}

/// The writing modes of a box and of its containing block.
fn flows(space: Mode, direction: Direction, style: &ComputedStyle) -> Flows {
    Flows { outer: (space, direction), own: (Mode::of(style.writing_mode), style.direction) }
}

/// The alignments of a box without an anchor. `None`: the usual case, in which the box has none.
pub(super) fn plain(b: &LayoutBox, space: Mode, direction: Direction) -> Option<[Align; 2]> {
    let normal = |s: &ComputedStyle| {
        matches!(s.align_self, AlignSelf::Auto | AlignSelf::Normal | AlignSelf::Stretch) && matches!(s.justify_self, JustifySelf::Auto | JustifySelf::Normal | JustifySelf::Stretch)
    };
    if normal(&b.style) {
        return None;
    }
    let style = b.style.physical.as_ref().unwrap_or(&b.style);
    Some(align_in(wishes(style, flows(space, direction, style)), b.style.space, None))
}

/// A possible anchor.
#[derive(Clone)]
struct Entry {
    /// In the space of the containing block.
    rect: Rect,
    node: Option<NodeId>,
    steps: Steps,
}

/// The anchors with a name: the name, the element that limits it (`ScopeLink`), and one tree of the anchor
/// (`AnchorProps::trees`) with its place in the pair.
type NameKey = (Rc<str>, Option<NodeId>, Option<NodeId>, usize);

/// The possible anchors in the fragment of a containing block.
#[derive(Default)]
pub(super) struct Index<'p> {
    /// The index of the containing block around this one, and the place of this fragment in it.
    up: Option<(&'p Index<'p>, Point)>,
    entries: Vec<Entry>,
    /// The place of a box in `entries`.
    places: HashMap<u32, usize>,
    /// The last anchor for each key: its `order` and its place in `entries`.
    names: HashMap<NameKey, (u32, usize)>,
    /// The elements that opened a popover.
    sources: HashMap<NodeId, usize>,
    /// The number of children of the containing block that the index has.
    children: usize,
    /// The bytes that the meter counts.
    bytes: usize,
}

impl Drop for Index<'_> {
    fn drop(&mut self) {
        meter::sub(self.bytes);
    }
}

/// An anchor that a box found.
struct Found {
    /// A copy with the rectangle in the space of the containing block of the box.
    entry: Entry,
    /// The index that has it, and its place there.
    at: (usize, usize),
}

impl<'p> Index<'p> {
    /// The index for a box that gets `child` as its containing block. `by` is the place of the fragment.
    pub(super) fn around(&'p self, by: Point) -> Index<'p> {
        let mut index = Index::default();
        index.up = Some((self, by));
        index
    }

    /// Adds the fragments of `frag` that the index does not have.
    fn fill(&mut self, frag: &Fragment, input: &AnchorInput, room: &mut usize) {
        let viewport = frag.as_box().is_some_and(|b| b.role == "viewport");
        let flat = frag.as_box().is_some_and(|b| b.style.space == Mode::Htb);
        let from = self.children;
        let mut walk = Walk { index: self, input, room, flat };
        for c in frag.children.iter().skip(from) {
            let fixed = c.as_box().is_some_and(|b| b.style.position == Position::Fixed);
            let steps = if viewport && !fixed { push(&None, Link::Page(-1.0), None) } else { None };
            walk.fragment(c, Point::default(), None, &steps);
        }
        self.children = frag.children.len();
    }

    /// The best anchor of this index and of the ones around it. `find` gives the `order` of an anchor and its place.
    fn search(&self, room: &mut usize, find: impl Fn(&Index) -> Option<(u32, usize)>) -> Option<Found> {
        let mut best: Option<(u32, usize, usize, &Entry, Point)> = None;
        let (mut index, mut level, mut off) = (self, 0, Point::default());
        loop {
            *room = room.checked_sub(1)?;
            if let Some((order, i)) = find(index).filter(|f| best.as_ref().is_none_or(|b| f.0 > b.0)) {
                best = Some((order, level, i, &index.entries[i], off));
            }
            let Some((up, by)) = index.up else { break };
            off = Point::new(off.x - by.x, off.y - by.y);
            (index, level) = (up, level + 1);
        }
        let (_, level, i, entry, off) = best?;
        Some(Found { entry: Entry { rect: entry.rect.translate(off.x, off.y), ..entry.clone() }, at: (level, i) })
    }

    /// The last anchor with the name that the box can use.
    fn named(&self, name: &Rc<str>, style: &ComputedStyle, room: &mut usize) -> Option<Found> {
        let scopes = &style.inherited.anchor_scopes;
        *room = room.saturating_sub(scopes.as_ref().map_or(0, |s| s.len()));
        let scope = ScopeLink::of(scopes, name);
        let [tree, shadow] = style.anchor.trees;
        let key = |tree: Option<NodeId>, place: usize| (name.clone(), scope, tree, place);
        let keys = [Some(key(tree, 0)), tree.map(|t| key(Some(t), 1)), shadow.map(|s| key(Some(s), 0))];
        self.search(room, |index| keys.iter().flatten().filter_map(|k| index.names.get(k).copied()).max())
    }

    /// The default anchor of a box.
    fn default_of(&self, style: &ComputedStyle, node: Option<NodeId>, input: &AnchorInput, room: &mut usize) -> Option<Found> {
        match &style.anchor.anchor {
            PositionAnchor::None => None,
            PositionAnchor::Normal if style.anchor.area.is_none() => None,
            PositionAnchor::Name(name) => self.named(name, style, room),
            PositionAnchor::Normal | PositionAnchor::Auto => {
                let source = input.sources.of.get(&node?)?;
                self.search(room, |index| index.sources.get(source).map(|i| (0, *i)))
            }
        }
    }
}

struct Walk<'a, 'b, 'p> {
    index: &'a mut Index<'p>,
    input: &'a AnchorInput<'b>,
    room: &'a mut usize,
    /// True if the coordinates are physical: then the transforms count.
    flat: bool,
}

impl Walk<'_, '_, '_> {
    fn fragment(&mut self, f: &Fragment, off: Point, matrix: Option<&Matrix4>, steps: &Steps) {
        if *self.room == 0 || crate::guard::stack_low() {
            return;
        }
        *self.room -= 1;
        let rect = f.rect.translate(off.x, off.y);
        let Some(b) = f.as_box() else {
            for c in &f.children {
                self.fragment(c, Point::new(rect.x, rect.y), matrix, steps);
            }
            return;
        };
        self.of_box(f, b, rect, matrix, steps);
    }

    fn of_box(&mut self, f: &Fragment, b: &BoxFrag, rect: Rect, matrix: Option<&Matrix4>, steps: &Steps) {
        let moves = b.style.position == Position::Sticky || b.sticky.anchor.is_some();
        let steps = match b.node.filter(|_| moves) {
            Some(n) => push(steps, Link::Moved(n), None),
            None => steps.clone(),
        };
        let own = (self.flat && b.style.has_transform() && !b.inline).then(|| {
            let own = crate::paint::build::transform_matrix_3d(&b.style, &rect);
            matrix.map_or(own, |m| m.mul(&own))
        });
        let matrix = own.as_ref().or(matrix);
        let bounds = |r: Rect| matrix.map_or(r, |m| m.homography().bounds(&r));
        self.entry(b, bounds(rect), &steps);
        if f.children.is_empty() {
            return;
        }
        let steps = match b.node {
            _ if b.inline || !b.style.clips_overflow() => steps,
            Some(n) if b.style.scrolls() => push(&steps, Link::Scroll(n), Some(bounds(rect.inset(&b.border)))),
            _ => push(&steps, Link::Clip, Some(bounds(rect.inset(&b.border)))),
        };
        for c in &f.children {
            self.fragment(c, Point::new(rect.x, rect.y), matrix, &steps);
        }
    }

    fn entry(&mut self, b: &BoxFrag, rect: Rect, steps: &Steps) {
        let names: &[Rc<str>] = if b.style.has_anchor_properties() { &b.style.anchor.names.0 } else { &[] };
        let source = b.node.filter(|n| self.input.sources.all.contains(n));
        if names.is_empty() && source.is_none() {
            return;
        }
        let i = self.index.entries.len();
        if let Some(at) = self.index.places.get(&b.order) {
            // A box with more than one fragment: the anchor is the rectangle around them.
            let e = &mut self.index.entries[*at];
            if e.node == b.node {
                e.rect = e.rect.union(&rect);
                return;
            }
        }
        // Many anchors can have one long list of names.
        let names = &names[..names.len().min(*self.room)];
        *self.room -= names.len();
        let scopes = &b.style.inherited.anchor_scopes;
        let [tree, host] = b.style.anchor.trees;
        for name in names {
            *self.room = self.room.saturating_sub(scopes.as_ref().map_or(0, |s| s.len()));
            let scope = ScopeLink::of(scopes, name);
            for (place, tree) in [(0, Some(tree)), (1, host.map(Some))] {
                let Some(tree) = tree else { continue };
                let last = self.index.names.entry((name.clone(), scope, tree, place)).or_insert((b.order, i));
                *last = (*last).max((b.order, i));
            }
        }
        if let Some(n) = source {
            self.index.sources.entry(n).or_insert(i);
        }
        self.index.places.insert(b.order, i);
        self.index.entries.push(Entry { rect, node: b.node, steps: steps.clone() });
        let bytes = 2 * (std::mem::size_of::<Entry>() + names.len() * 2 * std::mem::size_of::<(NameKey, (u32, usize))>());
        meter::add(bytes);
        self.index.bytes += bytes;
    }
}

/// The containing block of a box, in two spaces.
struct Frame {
    space: Mode,
    direction: Direction,
    /// The size of the fragment of the containing block in `space`, and its physical size.
    outer: GSize,
    physical: GSize,
    /// The physical containing block.
    rect: Rect,
    /// True if the viewport scrolls the box.
    scrolls: bool,
}

/// One position option of a box, before its layout.
struct Choice {
    /// With the physical properties.
    style: ComputedStyle,
    /// The containing block of the option: the area, or the containing block of the box.
    cell: Rect,
    wishes: [Wish; 2],
    default: Option<Found>,
    /// The default anchor at its place for the scroll offsets.
    anchor: Option<Rect>,
    axes: [bool; 2],
    /// The sides of `cell` with the insets that move with the anchor.
    moving: [bool; 4],
}

/// The result of the layout of one option.
struct Done {
    frag: Fragment,
    fits: bool,
    range: [f32; 4],
}

/// The scroll offsets for a layout. An offset that the list does not have is the offset of now.
struct Frozen<'a, 'b> {
    offsets: Offsets,
    input: &'a AnchorInput<'b>,
}

impl Frozen<'_, '_> {
    fn of(&mut self, link: Link) -> Point {
        match link {
            Link::Page(sign) => {
                let p = *self.offsets.page.get_or_insert(self.input.scroll);
                Point::new(p.x * sign, p.y * sign)
            }
            Link::Scroll(n) => {
                let at = self.offsets.list.iter().position(|e| e.0 == n).unwrap_or_else(|| {
                    self.offsets.list.push((n, (self.input.scroll_of)(n)));
                    self.offsets.list.len() - 1
                });
                let p = self.offsets.list[at].1;
                Point::new(-p.x, -p.y)
            }
            Link::Moved(_) | Link::Clip => Point::default(),
        }
    }

    fn sum(&mut self, steps: &[Step]) -> Point {
        steps.iter().fold(Point::default(), |a, s| {
            let p = self.of(s.link);
            Point::new(a.x + p.x, a.y + p.y)
        })
    }
}

/// The steps that move an anchor and not the box.
fn steps_of(e: &Entry, frame: &Frame) -> Vec<Step> {
    let mut out = Vec::new();
    let mut at = e.steps.as_deref();
    let mut page = false;
    while let Some(list) = at {
        let mut step = list.step;
        step.clip = step.clip.map(|c| flip::rerect(c, frame.space, Mode::Htb, frame.outer));
        if matches!(step.link, Link::Page(_)) {
            page = true;
            if !frame.scrolls {
                out.push(step);
            }
        } else {
            out.push(step);
        }
        at = list.up.as_deref();
    }
    if frame.scrolls && !page {
        out.push(Step { link: Link::Page(1.0), clip: None });
    }
    out
}

/// The place of an anchor for the scroll offsets, with physical coordinates.
fn place_of(e: &Entry, frame: &Frame, frozen: &mut Frozen) -> Rect {
    let by = frozen.sum(&steps_of(e, frame));
    flip::rerect(e.rect, frame.space, Mode::Htb, frame.outer).translate(by.x, by.y)
}

/// The value of an anchor function in pixels. `from` has the side that each side of the box was before the tactics of
/// the option: the function was written for that side.
fn function(f: &AnchorFn, place: AnchorPlace, rect: Rect, cell: Rect, from: &Sides, flows: Flows) -> Option<f32> {
    // The side that `side` is after the tactics.
    let now = |side: usize| from.iter().position(|s| *s == side).unwrap_or(side);
    let edge = |side: usize| match side {
        0 => rect.y,
        1 => rect.right(),
        2 => rect.bottom(),
        _ => rect.x,
    };
    if let AnchorPart::Size(dim) = f.part {
        let turned = from[0] % 2 == 1;
        let vertical = match (dim, place) {
            (None, AnchorPlace::Inset(side)) => side % 2 == 0,
            (None, AnchorPlace::Axis(axis)) => axis == 0,
            (Some(dim), _) => {
                turned
                    != match dim {
                        AnchorDim::Width => false,
                        AnchorDim::Height => true,
                        AnchorDim::Block => !flows.outer.0.is_vertical(),
                        AnchorDim::Inline => flows.outer.0.is_vertical(),
                        AnchorDim::SelfBlock => !flows.own.0.is_vertical(),
                        AnchorDim::SelfInline => flows.own.0.is_vertical(),
                    }
            }
        };
        return Some(if vertical { rect.height } else { rect.width });
    }
    let AnchorPlace::Inset(side) = place else { return None };
    let was = from[side];
    // The sides at the start and at the end of the axis: the axis 0 is horizontal.
    let axis = usize::from(was.is_multiple_of(2));
    let (low, high) = [(3, 1), (0, 2)][axis];
    let ends = |flow| if starts_low(axis, flow) { (low, high) } else { (high, low) };
    let part = match f.part {
        AnchorPart::Side(AnchorSide::Center) => Err(0.5),
        AnchorPart::Percent(p) => Err(p),
        AnchorPart::Side(side) => Ok(match side {
            AnchorSide::Inside => was,
            AnchorSide::Outside => (was + 2) % 4,
            AnchorSide::Top => 0,
            AnchorSide::Right => 1,
            AnchorSide::Bottom => 2,
            AnchorSide::Left => 3,
            AnchorSide::Start => ends(flows.outer).0,
            AnchorSide::End => ends(flows.outer).1,
            AnchorSide::SelfStart => ends(flows.own).0,
            _ => ends(flows.own).1,
        }),
        AnchorPart::Size(_) => return None,
    };
    let at = match part {
        Ok(s) if s % 2 != was % 2 => return None,
        Ok(s) => edge(now(s)),
        Err(p) => {
            let (start, end) = ends(flows.outer);
            let (start, end) = (edge(now(start)), edge(now(end)));
            start + (end - start) * p
        }
    };
    Some(match side {
        0 => at - cell.y,
        1 => cell.right() - at,
        2 => cell.bottom() - at,
        _ => at - cell.x,
    })
}

impl<'a> LayoutCx<'a> {
    /// Keeps a box for the rest of the layout.
    fn keep(&mut self, b: LayoutBox) -> &'a LayoutBox {
        meter::add(meter::STYLE);
        let (b, rest) = self.alts.0.get_or_init(|| (b, Box::default()));
        self.alts = rest;
        b
    }

    /// The index of the anchors in `frag`.
    pub(super) fn index(&mut self, index: &mut Index, frag: &Fragment) {
        index.fill(frag, self.anchors, &mut self.anchor_walk);
    }

    /// One option of a box: `item` is an item of `position-try-fallbacks`.
    fn option(&mut self, b: &LayoutBox, base: &ComputedStyle, item: Option<usize>, frame: &Frame, index: &Index, frozen: &mut Frozen) -> Option<Choice> {
        let flows = flows(frame.space, frame.direction, base);
        let mut from: Sides = [0, 1, 2, 3];
        let mut style = match item {
            None => base.clone(),
            Some(i) => match &base.anchor.tries.0[i] {
                TryItem::Area(area) => {
                    let mut s = base.clone();
                    s.anchor.area = *area;
                    s
                }
                TryItem::Rule(name, tactics) => {
                    let mut s = match name {
                        Some(_) => (**base.anchor.styles.get(i)?.as_ref()?).clone(),
                        None => base.clone(),
                    };
                    from = apply_tactics(&mut s, tactics, flows);
                    s
                }
            },
        };
        let default = index.default_of(&style, b.node, self.anchors, &mut self.anchor_walk);
        let anchor = default.as_ref().map(|d| place_of(&d.entry, frame, frozen));
        let c = frame.rect;
        let lines = anchor.and_then(|a| Some((a, style.anchor.area.lines(flows)?)));
        let (mut axes, mut moving) = ([false; 2], [false; 4]);
        let mut cell = c;
        let mut wishes = wishes(&style, flows);
        if let Some((a, lines)) = lines {
            let at = [[c.x.min(a.x), a.x, a.right(), c.right().max(a.right())], [c.y.min(a.y), a.y, a.bottom(), c.bottom().max(a.bottom())]];
            let [(x0, x1), (y0, y1)] = lines;
            cell = Rect::new(at[0][x0], at[1][y0], at[0][x1] - at[0][x0], at[1][y1] - at[1][y0]);
            axes = [true; 2];
            moving = [y0, x1, y1, x0].map(|line| matches!(line, 1 | 2));
            for (wish, lines) in wishes.iter_mut().zip(lines) {
                if *wish == Wish::Normal {
                    *wish = match lines {
                        (0, 1 | 2) => Wish::High,
                        (_, 3) if lines.0 != 0 => Wish::Low,
                        _ => Wish::Anchor,
                    };
                }
            }
            let margins = [&mut style.margin_top, &mut style.margin_right, &mut style.margin_bottom, &mut style.margin_left];
            margins.into_iter().filter(|m| m.is_auto()).for_each(|m| *m = Size::ZERO);
        }
        for (axis, wish) in wishes.iter().enumerate() {
            let centered = *wish == Wish::Anchor && anchor.is_some();
            if lines.is_some() || centered {
                let insets = if axis == 0 { [&mut style.left, &mut style.right] } else { [&mut style.top, &mut style.bottom] };
                let alone = insets.iter().filter(|i| i.is_auto()).count() == 1;
                for i in insets.into_iter().filter(|i| i.is_auto() && !alone) {
                    *i = Size::ZERO;
                }
            }
            axes[axis] |= centered;
        }
        let finder = style.clone();
        let (mut used, mut named) = ([false; 2], [false; 4]);
        style.place_anchors(&mut |place, f| {
            let found = match &f.name {
                Some(name) => Some(index.named(name, &finder, &mut self.anchor_walk)?),
                None => None,
            };
            let other = found.filter(|f| default.as_ref().is_none_or(|d| d.at != f.at));
            let rect = match &other {
                Some(f) => place_of(&f.entry, frame, frozen),
                None => anchor?,
            };
            let v = function(f, place, rect, cell, &from, flows)?;
            if let (AnchorPlace::Inset(side), true, false) = (place, other.is_none(), matches!(f.part, AnchorPart::Size(_))) {
                used[usize::from(side % 2 == 0)] = true;
                named[side] = true;
            }
            Some(v)
        });
        for i in 0..4 {
            axes[i / 2] |= used[i / 2];
            moving[i] |= named[i];
        }
        Some(Choice { style, cell, wishes, default, anchor, axes, moving })
    }

    /// Lays out one option.
    fn layout_option(&mut self, entry: &AbsPending<'a>, choice: &Choice, frame: &Frame) -> Done {
        let b = entry.b;
        let own = b.style.space;
        let style = Rc::new(choice.style.clone());
        let inner = b.children.first().filter(|_| b.kind == BoxKind::Orthogonal).and_then(|i| i.with_style(logical_style(&style, i.style.space), None));
        let copy = b.with_style(logical_style(&style, own), inner.map(|i| vec![i].into()));
        let alt = match copy {
            Some(copy) => self.keep(copy),
            None => b,
        };
        let to_own = |r: Rect| flip::rerect(r, Mode::Htb, own, frame.physical);
        let cell = to_own(choice.cell);
        let center = choice.anchor.map(|a| {
            let a = to_own(a);
            Point::new(a.x + a.width / 2.0 - cell.x, a.y + a.height / 2.0 - cell.y)
        });
        let placement = Placement { align: align_in(choice.wishes, own, center), limit: to_own(choice.cell.union(&frame.rect)) };
        let outer = own.size(frame.physical);
        let cb_rtl = frame.direction == Direction::Rtl && own == frame.space;
        let pos = flip::repoint(entry.pos, frame.space, own, frame.outer);
        let (mut frag, room) = self.layout_absolute(alt, cell, cb_rtl, pos, entry.anchor, Some(placement));
        // The fragments show the style of the box: the paint knows the box by it.
        let names = [Some((alt, b)), alt.children.first().zip(b.children.first()).filter(|_| b.kind == BoxKind::Orthogonal)];
        let restore = |f: &mut Fragment| {
            for (alt, b) in names.into_iter().flatten() {
                if let Some(bf) = f.as_box_mut().filter(|bf| Rc::ptr_eq(&bf.style, &alt.style)) {
                    bf.style = b.style.clone();
                }
            }
        };
        restore(&mut frag);
        frag.children.iter_mut().for_each(restore);
        let m = frag.as_box().map(|b| b.margin).unwrap_or_default();
        let outside = Rect::new(frag.rect.x - m.left, frag.rect.y - m.top, frag.rect.width + m.left + m.right, frag.rect.height + m.top + m.bottom);
        let [outside, room] = [outside, room].map(|r| flip::rerect(r, own, Mode::Htb, outer));
        // The room on each side. A side that moves with the anchor keeps its distance.
        let gaps = [outside.y - room.y, room.right() - outside.right(), room.bottom() - outside.bottom(), outside.x - room.x];
        let fits = gaps.iter().all(|g| *g >= -0.02);
        let limit = |side: usize| if choice.moving[side] { f32::INFINITY } else { gaps[side] + 0.02 };
        let range = if fits { [-limit(3), limit(1), -limit(0), limit(2)] } else { [1.0, -1.0, 1.0, -1.0] };
        Done { frag, fits, range }
    }

    /// Lays out a box with an anchor. `cb` is the containing block, relative to `frag`, in the space of `frag`. The
    /// result is in the space of the box (`AbsPending`).
    pub(super) fn layout_anchored(&mut self, entry: &AbsPending<'a>, frag: &Fragment, index: &mut Index, cb: Rect, scrolls: bool) -> Fragment {
        self.index(index, frag);
        let (space, direction) = frag.as_box().map_or((Mode::Htb, Direction::Ltr), |b| (b.style.space, b.style.direction));
        let outer = GSize::new(frag.rect.width, frag.rect.height);
        let frame = Frame { space, direction, outer, physical: space.size(outer), rect: flip::rerect(cb, space, Mode::Htb, outer), scrolls };
        let b = entry.b;
        let base = b.style.physical.clone().unwrap_or_else(|| b.style.clone());
        let (tries, order) = (base.anchor.tries.clone(), base.anchor.order);
        let input = self.anchors;
        let old = b.node.and_then(|n| input.states.get(&n)).cloned();
        let frozen = |offsets: Offsets| Frozen { offsets, input };
        let now = || frozen(Offsets::default());
        let mark = self.abs.len();
        let count = if self.option_room == 0 { 0 } else { tries.0.len().min(MAX_TRIES) };

        // The selected option: its number, its layout, and the scroll offsets.
        let mut best: Option<(Option<usize>, Choice, Done, Offsets)> = None;
        if count > 0 {
            if let Some(old) = old.as_ref().filter(|o| o.tries == tries && o.order == order) {
                // The option of the last layout stays while it fits at the scroll offsets of now.
                let mut at = frozen(old.others.clone());
                if let Some(choice) = self.option(b, &base, old.choice, &frame, index, &mut at) {
                    let done = self.try_option(entry, &choice, &frame);
                    if done.fits {
                        let mut then = frozen(old.offsets.clone());
                        let choice_then = self.option(b, &base, old.choice, &frame, index, &mut then);
                        best = match choice_then.filter(|_| then.offsets != at.offsets) {
                            Some(choice) => {
                                self.abs.truncate(mark);
                                let done = self.try_option(entry, &choice, &frame);
                                Some((old.choice, choice, done, then.offsets))
                            }
                            None => Some((old.choice, choice, done, at.offsets)),
                        };
                    }
                }
            }
            if best.is_none() {
                let mut options: Vec<(Option<usize>, Choice, Offsets)> = Vec::new();
                for i in std::iter::once(None).chain((0..count).map(Some)) {
                    let mut at = now();
                    if let Some(choice) = self.option(b, &base, i, &frame, index, &mut at) {
                        options.push((i, choice, at.offsets));
                    }
                }
                if let Some(axis) = order.axis(Mode::of(base.writing_mode)) {
                    let room = |c: &Choice| {
                        let size = if axis == 0 { c.cell.width } else { c.cell.height };
                        let insets = if axis == 0 { [&c.style.left, &c.style.right] } else { [&c.style.top, &c.style.bottom] };
                        insets.iter().fold(size, |s, i| s - i.resolve(Some(size)).unwrap_or(0.0))
                    };
                    options.sort_by(|a, b| room(&b.1).total_cmp(&room(&a.1)));
                }
                for (i, choice, offsets) in options {
                    if self.option_room == 0 {
                        break;
                    }
                    self.abs.truncate(mark);
                    let done = self.try_option(entry, &choice, &frame);
                    if done.fits {
                        best = Some((i, choice, done, offsets));
                        break;
                    }
                }
            }
        }
        let best = best.or_else(|| {
            self.abs.truncate(mark);
            // The style of the box itself stays too, and with it the scroll offsets.
            let keep = old.filter(|o| count == 0 || (o.choice.is_none() && o.tries == tries && o.order == order));
            let keep = keep.map(|o| o.offsets.clone()).unwrap_or_default();
            let mut at = frozen(keep);
            let choice = self.option(b, &base, None, &frame, index, &mut at)?;
            let done = self.layout_option(entry, &choice, &frame);
            Some((None, choice, done, at.offsets))
        });
        let Some((item, choice, done, offsets)) = best else {
            // The first option is always there.
            return self.make_box(b, GSize::new(0.0, 0.0), &self.dims(&b.style, 0.0), "block");
        };
        let steps = choice.default.as_ref().map(|d| steps_of(&d.entry, &frame)).unwrap_or_default();
        let mut then = frozen(offsets);
        let remembered = then.sum(&steps);
        let current = now().sum(&steps);
        let on = |axis: usize, v: f32| if choice.axes[axis] { v } else { 0.0 };
        let follows = |link: Link| steps.iter().any(|s| s.link == link);
        let others = Offsets {
            page: then.offsets.page.filter(|_| !follows(Link::Page(1.0)) && !follows(Link::Page(-1.0))),
            list: then.offsets.list.iter().filter(|e| !follows(Link::Scroll(e.0))).copied().collect(),
        };
        let mut frag = done.frag;
        let style = (item.is_some() || base.has_anchor_lengths()).then(|| Rc::new(choice.style));
        let data = AnchorFrag {
            anchor: choice.default.as_ref().map(|d| flip::rerect(d.entry.rect, space, Mode::Htb, outer)),
            steps: steps.into(),
            remembered,
            axes: choice.axes,
            range: (count > 0).then_some(done.range),
            laid: Point::new(on(0, current.x - remembered.x), on(1, current.y - remembered.y)),
            overflows: !done.fits,
            visibility: base.anchor.visibility,
            state: Rc::new(AnchorState { choice: item, tries, order, offsets: then.offsets, others, style }),
            hidden: Cell::new(false),
        };
        frag.set_anchor(data);
        frag
    }

    /// Lays out one of the options, and counts its work.
    fn try_option(&mut self, entry: &AbsPending<'a>, choice: &Choice, frame: &Frame) -> Done {
        let done = self.layout_option(entry, choice, frame);
        self.option_room = self.option_room.saturating_sub(64 + done.frag.count());
        done
    }
}

/// The anchor walk and the options of a new layout.
pub(super) const ROOM: (usize, usize) = (MAX_WALK, MAX_OPTIONS);
