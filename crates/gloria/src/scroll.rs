//! The moves of a scroll offset: scroll snapping (CSS Scroll Snap 1) and smooth scrolling (CSSOM View, section 3.1).
//!
//! `Core::move_scroll` is the scroll of a script and of the page: it puts the end of the scroll at a snap position,
//! and it moves the offset now or with the clock of the page. The scroll of the user moves the offset at once
//! (`Core::scroll_node`, `Core::scroll_to`); `Core::user_scrolled` records it, and the container snaps when the
//! user rests. A target of `None` is the viewport, which has the properties of the root element.

use crate::dom::{Dom, DomTree, NodeId};
use crate::geom::{Point, Rect};
use crate::page::Core;
use crate::paint::build::{Map, ScrollRange};
use crate::style::{ComputedStyle, Direction, Overflow, Position, ScrollBehavior, Size, SnapAlign, SnapAxis};
use crate::writing::Mode;
use std::rc::Rc;

/// The time without a scroll of the user after which a container snaps, in milliseconds.
const REST: f64 = 150.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Behavior {
    /// The value of `scroll-behavior` of the container.
    Auto,
    Instant,
    Smooth,
}

/// The intended end of a scroll (CSS Scroll Snap 1, section 6.1).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Intent {
    /// A position: the nearest snap position is the end.
    End,
    /// A distance: the end is in the direction of the scroll, and `scroll-snap-stop` applies.
    Direction,
}

struct Smooth {
    target: Option<NodeId>,
    from: Point,
    to: Point,
    start: f64,
    end: f64,
}

/// A scroll of the user that a container with snap positions got.
struct Rest {
    target: Option<NodeId>,
    /// The offset before the scroll.
    from: Point,
    /// The time of the snap. `INFINITY` while a finger scrolls.
    due: f64,
    intent: Intent,
}

/// The areas whose snap positions a container has, on the x axis and on the y axis.
struct Snapped {
    target: Option<NodeId>,
    areas: [Option<NodeId>; 2],
}

/// The scrolls of a document that are not at their end.
#[derive(Default)]
pub(crate) struct Motion {
    smooth: Vec<Smooth>,
    rest: Vec<Rest>,
    snapped: Vec<Snapped>,
}

impl Motion {
    /// True while a scroll of the container is not at its end: `scrollend` waits.
    pub fn moves(&self, target: Option<NodeId>) -> bool {
        self.smooth.iter().any(|s| s.target == target) || self.rest.iter().any(|r| r.target == target)
    }

    fn stop(&mut self, target: Option<NodeId>) {
        self.smooth.retain(|s| s.target != target);
        self.rest.retain(|r| r.target != target);
    }

    /// The time at which the page must move an offset.
    pub fn next_wake(&self, now: f64) -> Option<f64> {
        if !self.smooth.is_empty() {
            return Some(now);
        }
        // The end of the scroll of a finger is an event of the host.
        self.rest.iter().map(|r| r.due).filter(|t| t.is_finite()).reduce(f64::min)
    }

    /// The nodes that the collector must keep.
    pub fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        let areas = self.snapped.iter().flat_map(|s| s.areas.iter().copied().chain([s.target]));
        areas.chain(self.smooth.iter().map(|s| s.target)).chain(self.rest.iter().map(|r| r.target)).flatten()
    }
}

/// A snap area: the border box of an element with its `scroll-margin`, in the coordinates of the scroll offset.
struct Area {
    node: NodeId,
    rect: Rect,
    /// The alignment on the x axis and on the y axis, for a container whose start is at the left and at the top.
    align: [SnapAlign; 2],
    always: bool,
}

/// What the search for a snap position needs.
struct Areas {
    list: Vec<Area>,
    /// The snapport: the scrollport without `scroll-padding`, at the scroll offset zero.
    port: Rect,
    range: ScrollRange,
    /// True for the axes that snap.
    axes: [bool; 2],
    mandatory: bool,
}

/// One end of a scroll on one axis.
#[derive(Clone, Copy)]
struct Found {
    area: usize,
    at: f32,
    distance: f32,
}

fn part(r: &Rect, axis: usize) -> (f32, f32) {
    if axis == 0 { (r.x, r.width) } else { (r.y, r.height) }
}

fn get(p: Point, axis: usize) -> f32 {
    if axis == 0 { p.x } else { p.y }
}

impl Areas {
    /// The snap position of an area on an axis, and the offsets at which an area that is larger than the
    /// snapport fills it: each of them is a snap position too.
    fn positions(&self, area: &Area, axis: usize) -> Option<(f32, Option<(f32, f32)>)> {
        let ((a, size), (p, view)) = (part(&area.rect, axis), part(&self.port, axis));
        let limit = |v: f32| v.clamp(get(self.range.min, axis), get(self.range.max, axis));
        let at = match area.align[axis] {
            SnapAlign::None => return None,
            SnapAlign::Start => a - p,
            SnapAlign::Center => a - p + (size - view) / 2.0,
            SnapAlign::End => a - p + size - view,
        };
        Some((limit(at), (size > view).then(|| (limit(a - p), limit(a - p + size - view)))))
    }

    /// True if the area shows on an axis when the offset on that axis is `offset`.
    fn shows(&self, area: &Area, axis: usize, offset: f32) -> bool {
        let ((a, size), (p, view)) = (part(&area.rect, axis), part(&self.port, axis));
        a - offset <= p + view && a + size - offset >= p
    }

    /// The best snap position on an axis for a scroll from `from` to `to`. The area must show on the other axis,
    /// whose offset is `cross`.
    fn best(&self, axis: usize, from: f32, to: f32, cross: f32, intent: Intent) -> Option<Found> {
        if !self.axes[axis] {
            return None;
        }
        // A third of the snapport is near, as in Chrome.
        let near = if self.mandatory { f32::INFINITY } else { part(&self.port, axis).1 / 3.0 };
        let forward = (to - from).signum();
        let directed = intent == Intent::Direction && to != from;
        let mut best: Option<Found> = None;
        let mut stop: Option<Found> = None;
        for (i, area) in self.list.iter().enumerate() {
            let Some((at, cover)) = self.positions(area, axis).filter(|_| self.shows(area, 1 - axis, cross)) else { continue };
            for at in [Some(at), cover.map(|(a, b)| to.clamp(a, b.max(a)))].into_iter().flatten() {
                let ahead = (at - from) * forward;
                if directed && ahead <= 0.0 {
                    continue;
                }
                let found = Found { area: i, at, distance: (at - to).abs() };
                if found.distance <= near && best.is_none_or(|b| found.distance < b.distance) {
                    best = Some(found);
                }
                if directed && area.always && ahead < (to - from) * forward && stop.is_none_or(|s| ahead < (s.at - from) * forward) {
                    stop = Some(found);
                }
            }
        }
        if best.is_none() && directed {
            return self.best(axis, from, to, cross, Intent::End);
        }
        match (stop, best) {
            (Some(s), Some(b)) if (b.at - from) * forward <= (s.at - from) * forward => Some(b),
            (Some(s), _) => Some(s),
            _ => best,
        }
    }

    /// The end of a scroll and its areas on the two axes.
    fn snap(&self, from: Point, to: Point, intent: Intent) -> (Point, [Option<usize>; 2]) {
        let best = |axis: usize, cross: f32| self.best(axis, get(from, axis), get(to, axis), cross, intent);
        let mut x = best(0, to.y);
        let mut y = best(1, to.x);
        match (x, y) {
            (Some(a), Some(b)) => {
                // A snap on one axis can move the area of the other axis out of the view. The nearer one stays.
                if !self.shows(&self.list[a.area], 1, b.at) || !self.shows(&self.list[b.area], 0, a.at) {
                    if a.distance <= b.distance {
                        y = best(1, a.at);
                    } else {
                        x = best(0, b.at);
                    }
                }
            }
            (Some(a), None) => y = best(1, a.at),
            (None, Some(b)) => x = best(0, b.at),
            (None, None) if self.mandatory => {
                // No area shows at the end of the scroll: the nearest area that shows at its own positions.
                let own = |i: usize, axis: usize| {
                    let at = self.positions(&self.list[i], axis).filter(|_| self.axes[axis])?.0;
                    Some(Found { area: i, at, distance: (at - get(to, axis)).abs() })
                };
                let ends = (0..self.list.len()).filter_map(|i| {
                    let ends = [own(i, 0), own(i, 1)];
                    let at = |axis: usize| ends[axis].map_or(get(to, axis), |f| f.at);
                    let shows = self.shows(&self.list[i], 0, at(0)) && self.shows(&self.list[i], 1, at(1));
                    let distance = ends.iter().flatten().map(|f| f.distance * f.distance).sum::<f32>();
                    (shows && ends.iter().any(Option::is_some)).then_some((distance, ends))
                });
                if let Some((_, ends)) = ends.min_by(|a, b| a.0.total_cmp(&b.0)) {
                    [x, y] = ends;
                }
            }
            _ => {}
        }
        (Point::new(x.map_or(to.x, |f| f.at), y.map_or(to.y, |f| f.at)), [x.map(|f| f.area), y.map(|f| f.area)])
    }
}

/// The distances of `scroll-padding` for a scrollport: top, right, bottom, left.
pub(crate) fn padding(style: &ComputedStyle, width: f32, height: f32) -> [f32; 4] {
    let of = |s: &Size, base: f32| if let Size::Lp(l) = s { l.resolve_positive(base) } else { 0.0 };
    [of(&style.scroll_padding_top, height), of(&style.scroll_padding_right, width), of(&style.scroll_padding_bottom, height), of(&style.scroll_padding_left, width)]
}

/// A rectangle with `scroll-margin` around it.
pub(crate) fn with_margin(style: &ComputedStyle, r: Rect) -> Rect {
    let (top, right, bottom, left) = (style.scroll_margin_top, style.scroll_margin_right, style.scroll_margin_bottom, style.scroll_margin_left);
    Rect::new(r.x - left, r.y - top, (r.width + left + right).max(0.0), (r.height + top + bottom).max(0.0))
}

fn without(r: Rect, [top, right, bottom, left]: [f32; 4]) -> Rect {
    Rect::new(r.x + left, r.y + top, (r.width - left - right).max(0.0), (r.height - top - bottom).max(0.0))
}

/// One axis of a scroll that shows a rectangle: the new scroll offset. `start` and `size` give the place of the element in the
/// coordinates of the scroll offset, `view` is the size of the scrollport, and `now` is the current offset.
/// `how` is 0 for the left or the top edge, 1 for the center, 2 for the right or the bottom edge, and 3 for
/// the nearest edge. 4 is the rule of Chrome for the focus and for the text search: the center if no part of the
/// rectangle shows, and the nearest edge if a part shows.
fn into_view(how: u8, start: f32, size: f32, view: f32, now: f32) -> f32 {
    match how {
        0 => start,
        1 => start + (size - view) / 2.0,
        2 => start + size - view,
        4 if (start < now || start + size > now + view) && (start + size <= now || start >= now + view) => start + (size - view) / 2.0,
        _ => {
            let (before, after) = (start < now, start + size > now + view);
            // CSSOM View, "scroll a target into view": an element that is larger than the scrollport and that
            // fills it does not move.
            if before == after {
                now
            } else if (before && size <= view) || (after && size > view) {
                start
            } else {
                start + size - view
            }
        }
    }
}

/// The alignments of a scroll on the horizontal axis and on the vertical axis (`into_view`).
pub(crate) type Align = (u8, u8);

/// The center if no part shows, and the nearest edge if a part shows, on both axes.
pub(crate) const IF_NEEDED: Align = (4, 4);
/// The nearest edge on both axes.
pub(crate) const NEAREST: Align = (3, 3);

/// The alignments for the block axis and the inline axis of an element: 0 for `start`, 1 for `center`, 2 for `end`, and
/// 3 for `nearest`. The axes are the ones of the element in each container, as in Chrome.
pub(crate) fn aligned(dom: &Dom, n: NodeId, block: u8, inline: u8) -> Align {
    let (mode, rtl) = dom.style(n).map_or((Mode::Htb, false), |s| (Mode::of(s.writing_mode), s.direction == Direction::Rtl));
    let flip = |how: u8, yes: bool| match how {
        0 if yes => 2,
        2 if yes => 0,
        other => other,
    };
    match mode {
        Mode::Htb => (flip(inline, rtl), block),
        Mode::Vrl => (flip(block, true), flip(inline, rtl)),
        Mode::Vlr => (block, flip(inline, rtl)),
        Mode::Slr => (block, flip(inline, !rtl)),
    }
}

/// The documents around a frame that scroll too, so that a place in the frame shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Around {
    /// A script asked: only the documents with the origin of the frame.
    SameOrigin,
    /// The user works in the element with the focus: the document of another origin too, if the frame has the focus.
    Focus,
    /// The host asked.
    All,
}

/// A rectangle of a frame that the documents around the frame must show (`Page::show_around`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shown {
    /// The place in the viewport of the frame.
    pub rect: Rect,
    pub how: Align,
    pub behavior: Behavior,
    pub around: Around,
}

/// The element whose box is, or contains, the containing block of an element. `None` is the viewport. The second value is
/// true if the element has `position: fixed`.
pub(crate) fn containing_block(dom: &Dom, n: NodeId) -> (Option<NodeId>, bool) {
    let position = dom.style(n).map_or(Position::Static, |s| s.position);
    // The box of an element of the top layer is a child of the viewport.
    let top = dom.state(n).intersects(crate::dom::ElementState::TOP_LAYER);
    let mut cur = dom.flat_parent_element(n).filter(|_| !top);
    while let Some(p) = cur {
        let found = match position {
            Position::Fixed => dom.contains_fixed(p),
            Position::Absolute => dom.contains_absolute(p),
            _ => true,
        };
        if found {
            break;
        }
        cur = dom.flat_parent_element(p);
    }
    (cur, position == Position::Fixed)
}

/// The time of a smooth scroll in milliseconds. A long scroll is faster, and no scroll is longer than 1.5 seconds.
/// The times are near the ones of Chrome.
fn duration(from: Point, to: Point) -> f64 {
    let distance = f64::from((to.x - from.x).hypot(to.y - from.y));
    (28.0 * distance.powf(0.43)).clamp(50.0, 1500.0)
}

impl Core {
    /// The style that has the scroll properties of a container.
    pub(crate) fn scroll_style(&self, dom: &Dom, target: Option<NodeId>) -> Option<Rc<ComputedStyle>> {
        dom.style(target.or_else(|| dom.root_element())?).cloned()
    }

    fn scroll_offset_of(&self, dom: &Dom, target: Option<NodeId>) -> Point {
        target.map_or(self.scroll, |n| dom.scroll_offset(n))
    }

    fn scroll_range_of(&self, target: Option<NodeId>) -> ScrollRange {
        target.map_or(self.scroll_range, |n| self.scroll_area(n))
    }

    fn put_scroll(&mut self, dom: &mut Dom, target: Option<NodeId>, to: Point) {
        match target {
            Some(n) => self.scroll_node(dom, n, to),
            None => self.scroll_to(to.x, to.y),
        }
    }

    /// The scrollport of a container without `scroll-padding`, at the scroll offset zero, in the coordinates of
    /// the layout.
    pub(crate) fn snapport(&self, dom: &Dom, target: Option<NodeId>, style: &ComputedStyle) -> Option<Rect> {
        let port = match target {
            Some(n) => dom.layout_rect(n)?.inset(&style.border_widths()),
            None => Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height),
        };
        Some(without(port, padding(style, port.width, port.height)))
    }

    /// The snap areas of a container, and the number of the nodes that the walk read. `None` if it does not snap.
    fn snap_areas(&self, dom: &Dom, target: Option<NodeId>) -> Option<(Areas, u64)> {
        let style = self.scroll_style(dom, target)?;
        let kind = style.scroll_snap_type;
        if kind.axis == SnapAxis::None {
            return None;
        }
        let (mode, direction) = match target {
            Some(_) => (Mode::of(style.writing_mode), style.direction),
            None => (crate::direction::principal_mode(dom), crate::direction::principal(dom)),
        };
        let axes = match kind.axis {
            SnapAxis::None => [false; 2],
            SnapAxis::X => [true, false],
            SnapAxis::Y => [false, true],
            SnapAxis::Both => [true; 2],
            SnapAxis::Inline => [!mode.is_vertical(), mode.is_vertical()],
            SnapAxis::Block => [mode.is_vertical(), !mode.is_vertical()],
        };
        let port = self.snapport(dom, target, &style)?;
        let rtl = direction == Direction::Rtl;
        let flip = |a: SnapAlign, yes: bool| match a {
            SnapAlign::Start if yes => SnapAlign::End,
            SnapAlign::End if yes => SnapAlign::Start,
            other => other,
        };
        let physical = |[block, inline]: [SnapAlign; 2]| match mode {
            Mode::Htb => [flip(inline, rtl), block],
            Mode::Vrl => [flip(block, true), flip(inline, rtl)],
            Mode::Vlr => [block, flip(inline, rtl)],
            Mode::Slr => [block, flip(inline, !rtl)],
        };
        let top = target.or_else(|| dom.root_element())?;
        // The nearest box around a node that makes a space for its children (`ComputedStyle::makes_space`).
        type Space = Option<(Rc<ComputedStyle>, Rect)>;
        let mut list = Vec::new();
        let mut steps = 0;
        let mut open: Vec<(NodeId, Map, Space)> = dom.flat_children(top).map(|n| (n, Map::None, None)).collect();
        open.reverse();
        while let Some((n, mut map, mut space)) = open.pop() {
            steps += 1;
            let Some(s) = dom.style(n) else { continue };
            if s.position == Position::Fixed || dom.state(n).intersects(crate::dom::ElementState::TOP_LAYER) {
                continue;
            }
            let rect = dom.layout_rect(n);
            if let Some(rect) = rect {
                if s.has_transform() || s.in_space || s.makes_space() {
                    map = map.enter(s, &rect, space.as_ref().map(|(s, r)| (&**s, r)));
                    if s.makes_space() {
                        space = Some((s.clone(), rect));
                    }
                }
                if s.scroll_snap_align != [SnapAlign::None; 2] {
                    list.push(Area {
                        node: n,
                        rect: with_margin(s, map.bounds(rect)),
                        align: physical(s.scroll_snap_align),
                        always: s.scroll_snap_stop == crate::style::ScrollSnapStop::Always,
                    });
                }
            }
            // The areas in an inner scroll container belong to it. `overflow` of the `body` element can be the one
            // of the viewport.
            let of_viewport = target.is_none() && dom.is_html(n, "body");
            if matches!(s.overflow_x, Overflow::Visible | Overflow::Clip) || of_viewport {
                let from = open.len();
                open.extend(dom.flat_children(n).map(|c| (c, map.clone(), space.clone())));
                open[from..].reverse();
            }
        }
        Some((Areas { list, port, range: self.scroll_range_of(target), axes, mandatory: kind.mandatory }, steps))
    }

    /// The part of the visual viewport that `scroll-padding` of the document leaves free, at the scroll offset zero.
    pub(crate) fn view_port(&self, dom: &Dom) -> Rect {
        let view = self.view().rect;
        let full = Rect::new(0.0, 0.0, view.width, view.height);
        match self.scroll_style(dom, None) {
            Some(style) => without(full, padding(&style, self.viewport.width, self.viewport.height)),
            None => full,
        }
    }

    /// Puts the visual viewport at a place of the document: it moves in the layout viewport first, and then the
    /// layout viewport scrolls. Returns the steps of `move_scroll`.
    pub(crate) fn move_view(&mut self, dom: &mut Dom, to: Point, behavior: Behavior, intent: Intent) -> u64 {
        if self.view_room() == Point::default() {
            return self.move_scroll(dom, None, to, behavior, intent);
        }
        let now = self.view_scroll();
        let rest = self.pan(Point::new(to.x - now.x, to.y - now.y));
        self.move_scroll(dom, None, Point::new(self.scroll.x + rest.x, self.scroll.y + rest.y), behavior, intent)
    }

    /// Scrolls a container to an offset. The layout must be current. Returns the number of the nodes that the
    /// search for a snap position read: a native function counts them as steps.
    pub(crate) fn move_scroll(&mut self, dom: &mut Dom, target: Option<NodeId>, to: Point, behavior: Behavior, intent: Intent) -> u64 {
        self.motion.stop(target);
        let from = self.scroll_offset_of(dom, target);
        let mut to = self.scroll_range_of(target).clamp(to);
        let steps = self.snap_to(dom, target, from, &mut to, intent);
        if to == from {
            return steps;
        }
        let smooth = match behavior {
            Behavior::Auto => self.scroll_style(dom, target).is_some_and(|s| s.scroll_behavior == ScrollBehavior::Smooth),
            Behavior::Instant => false,
            Behavior::Smooth => true,
        };
        if !smooth {
            self.put_scroll(dom, target, to);
            return steps;
        }
        let start = self.clock_now();
        self.motion.smooth.push(Smooth { target, from, to, start, end: start + duration(from, to) });
        // The task of now can remove the element and collect. The next tasks read `held_nodes`.
        dom.document_data_mut().pinned.extend(target);
        steps
    }

    /// Scrolls so that an element shows: its box with `scroll-margin`, or its place in the drawing of an `svg` element. The
    /// layout must be current. Returns the steps of `move_scroll`.
    pub(crate) fn show_element(&mut self, dom: &mut Dom, n: NodeId, how: Align, behavior: Behavior, intent: Intent, around: Around) -> u64 {
        let Some(rect) = dom.layout_rect(n).or_else(|| Some(self.svg_rect(dom, n)?.0?.1)) else { return 0 };
        let rect = dom.style(n).map_or(rect, |s| with_margin(s, rect));
        self.show_rect(dom, n, rect, how, behavior, intent, around)
    }

    /// Scrolls each scroll container around a node, and then the viewport, so that a rectangle of the layout shows. The
    /// rectangle has no scroll offset. The documents around the frame follow in `Page::show_around`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn show_rect(&mut self, dom: &mut Dom, n: NodeId, rect: Rect, how: Align, behavior: Behavior, intent: Intent, around: Around) -> u64 {
        let (mut rect, mut steps, mut at) = (rect, 0, n);
        // The part of the rectangle that shows in a container with a new offset, at its place after the scroll. All of it, if
        // no part shows.
        let moved = |rect: Rect, port: Rect, to: Point| {
            let rect = rect.translate(-to.x, -to.y);
            Some(rect.intersect(&port)).filter(|r| r.width > 0.0 && r.height > 0.0).unwrap_or(rect)
        };
        let fixed = loop {
            let (next, fixed) = containing_block(dom, at);
            let Some(p) = next else { break fixed };
            at = p;
            let Some(style) = dom.style(p).filter(|s| s.scrolls()).cloned() else { continue };
            let Some(port) = self.snapport(dom, Some(p), &style) else { continue };
            let now = dom.scroll_offset(p);
            let to = Point::new(into_view(how.0, rect.x - port.x, rect.width, port.width, now.x), into_view(how.1, rect.y - port.y, rect.height, port.height, now.y));
            steps += self.move_scroll(dom, Some(p), to, behavior, intent);
            rect = moved(rect, port, self.destination(dom, Some(p)));
        };
        // A box with `position: fixed` does not move with the viewport.
        if !fixed {
            let (port, now) = (self.view_port(dom), self.view_scroll());
            let to = Point::new(into_view(how.0, rect.x - port.x, rect.width, port.width, now.x), into_view(how.1, rect.y - port.y, rect.height, port.height, now.y));
            steps += self.move_view(dom, to, behavior, intent);
            let to = self.destination(dom, None);
            rect = moved(rect, Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height), to);
        }
        self.shown = (self.frame_id != 0).then_some(Shown { rect, how, behavior, around });
        steps
    }

    /// The scroll offset of a container at the end of its smooth scroll.
    fn destination(&self, dom: &Dom, target: Option<NodeId>) -> Point {
        self.motion.smooth.iter().find(|s| s.target == target).map_or_else(|| self.scroll_offset_of(dom, target), |s| s.to)
    }

    /// Puts the end of a scroll at a snap position, and records its areas.
    fn snap_to(&mut self, dom: &mut Dom, target: Option<NodeId>, from: Point, to: &mut Point, intent: Intent) -> u64 {
        self.motion.snapped.retain(|s| s.target != target);
        let Some((areas, steps)) = self.snap_areas(dom, target) else { return 0 };
        let (end, found) = areas.snap(from, *to, intent);
        *to = end;
        let nodes = found.map(|i| i.map(|i| areas.list[i].node));
        if nodes != [None; 2] {
            dom.document_data_mut().pinned.extend(nodes.into_iter().chain([target]).flatten());
            self.motion.snapped.push(Snapped { target, areas: nodes });
        }
        steps
    }

    /// The layout changed: each container stays at the areas that it has (CSS Scroll Snap 1, section 6.3).
    pub(crate) fn snap_again(&mut self, dom: &mut Dom) {
        let snaps = |dom: &Dom, n: NodeId| dom.style(n).is_some_and(|s| s.scroll_snap_type.axis != SnapAxis::None);
        let mut targets: Vec<Option<NodeId>> = self.scroll_containers().filter(|n| snaps(dom, *n)).map(Some).collect();
        targets.sort();
        targets.extend(dom.root_element().filter(|r| snaps(dom, *r)).map(|_| None));
        self.motion.snapped.retain(|s| targets.contains(&s.target));
        for target in targets {
            if self.motion.moves(target) {
                continue;
            }
            let now = self.scroll_offset_of(dom, target);
            let old = self.motion.snapped.iter().find(|s| s.target == target).map_or([None; 2], |s| s.areas);
            let mut to = now;
            // The offset that keeps each area, and the nearest snap position for an axis without an area.
            if let Some((areas, _)) = self.snap_areas(dom, target).filter(|_| old != [None; 2]) {
                let kept = |axis: usize| {
                    let area = areas.list.iter().find(|a| Some(a.node) == old[axis])?;
                    let (at, cover) = areas.positions(area, axis)?;
                    let now = get(now, axis);
                    Some(if cover.is_some_and(|(a, b)| a <= now && now <= b) { now } else { at })
                };
                to = Point::new(kept(0).unwrap_or(now.x), kept(1).unwrap_or(now.y));
            }
            let mut end = to;
            self.snap_to(dom, target, to, &mut end, Intent::End);
            self.put_scroll(dom, target, end);
        }
    }

    /// The user moved a container from the offset `from`. A container with snap positions snaps when the user
    /// rests.
    pub(crate) fn user_scrolled(&mut self, dom: &Dom, target: Option<NodeId>, from: Point, finger: bool, intent: Intent) {
        self.metrics.end_largest();
        self.motion.smooth.retain(|s| s.target != target);
        if self.scroll_style(dom, target).is_none_or(|s| s.scroll_snap_type.axis == SnapAxis::None) {
            return;
        }
        let due = if finger { f64::INFINITY } else { self.clock_now() + REST };
        match self.motion.rest.iter_mut().find(|r| r.target == target) {
            Some(r) => r.due = due,
            None => self.motion.rest.push(Rest { target, from, due, intent }),
        }
    }

    /// Moves the offsets to their places at the time of the clock. `finger` is true while a finger scrolls.
    pub(crate) fn tick_scrolls(&mut self, dom: &mut Dom, finger: bool) {
        if self.motion.smooth.is_empty() && self.motion.rest.is_empty() {
            return;
        }
        let now = self.clock_now();
        let mut rested = Vec::new();
        self.motion.rest.retain_mut(|r| {
            if !finger && r.due == f64::INFINITY {
                r.due = now + REST;
            }
            let done = r.due <= now;
            if done {
                rested.push((r.target, r.from, r.intent));
            }
            !done
        });
        if !rested.is_empty() {
            self.update_layout(dom);
        }
        for (target, from, intent) in rested {
            let at = self.scroll_offset_of(dom, target);
            let mut to = at;
            self.snap_to(dom, target, from, &mut to, intent);
            if to != at {
                self.motion.smooth.push(Smooth { target, from: at, to, start: now, end: now + duration(at, to) });
            }
        }
        let mut moves = Vec::new();
        self.motion.smooth.retain(|s| {
            if s.target.is_some_and(|n| !dom.is_connected(n)) {
                return false;
            }
            let t = if s.end <= now { 1.0 } else { ((now - s.start) / (s.end - s.start)).clamp(0.0, 1.0) } as f32;
            // The speed is zero at the two ends.
            let part = t * t * (3.0 - 2.0 * t);
            let at = |a: f32, b: f32| if t == 1.0 { b } else { a + (b - a) * part };
            moves.push((s.target, Point::new(at(s.from.x, s.to.x), at(s.from.y, s.to.y))));
            t < 1.0
        });
        for (target, to) in moves {
            let to = self.scroll_range_of(target).clamp(to);
            self.put_scroll(dom, target, to);
        }
    }
}
