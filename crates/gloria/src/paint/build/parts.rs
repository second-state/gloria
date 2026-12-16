//! The parts of a box that the page paints above its content and that the user drags: the scroll bars of a scroll
//! container or of the viewport, and the resize handle (`resize`).

use super::*;
use crate::bars::{Hot, Look, Slot};

/// The length of the sides of the resize handle. It is also the smallest size that the user can give to a box.
pub(crate) const HANDLE: f32 = 15.0;
const MARGIN: f32 = 2.0;
const MIN_THUMB: f32 = 20.0;

/// The scroll bar of one axis, in the coordinates of the fragment tree.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bar {
    vertical: bool,
    /// The track is always in the color of the page, or `overflow: scroll` shows it.
    track_shows: bool,
    /// The place and the length of the track on the axis.
    start: f32,
    track: f32,
    /// The place of the bar on the other axis, and its thickness.
    cross: f32,
    thickness: f32,
    /// The length of one pixel of the screen: the scroll bars of the page do not grow with its scale.
    unit: f32,
    /// The distance from the start of the track to the thumb, and the length of the thumb.
    pub at: f32,
    thumb: f32,
    /// The length of the scrollport.
    pub view: f32,
    /// The range of the scroll offset on the axis.
    min: f32,
    max: f32,
    /// The page gives the bar its style (`crate::bars`).
    styled: bool,
    /// The place and the length of the full bar, and the lengths of its buttons in the order of `BUTTONS`.
    full: (f32, f32),
    buttons: [f32; 4],
}

/// The two buttons at the start of a bar and the two buttons at its end.
const BUTTONS: [Slot; 4] = [Slot::BackStart, Slot::ForwardStart, Slot::BackEnd, Slot::ForwardEnd];

impl Bar {
    /// The distance from the start of the track to a button.
    fn button_at(&self, i: usize) -> f32 {
        let from = if i < 2 { self.full.0 } else { self.full.0 + self.full.1 - self.buttons[2] - self.buttons[3] };
        from + if i % 2 == 1 { self.buttons[i - 1] } else { 0.0 } - self.start
    }

    /// The rectangle of a part of a bar with a style of the page. The thumb divides the track into two pieces.
    fn slot_rect(&self, slot: Slot) -> Rect {
        let middle = self.at + self.thumb / 2.0;
        match slot {
            Slot::Bar => self.rect(self.full.0 - self.start, self.full.1),
            Slot::Track => self.rect(0.0, self.track),
            Slot::Before => self.rect(0.0, middle),
            Slot::After => self.rect(middle, self.track - middle),
            Slot::Thumb => self.rect(self.at, self.thumb),
            button => BUTTONS.iter().position(|b| *b == button).map_or(Rect::default(), |i| self.rect(self.button_at(i), self.buttons[i])),
        }
    }

    fn rect(&self, from: f32, len: f32) -> Rect {
        if self.vertical {
            Rect::new(self.cross, self.start + from, self.thickness, len)
        } else {
            Rect::new(self.start + from, self.cross, len, self.thickness)
        }
    }

    /// The distance of a point from the start of the track.
    pub fn along(&self, p: Point) -> f32 {
        (if self.vertical { p.y } else { p.x }) - self.start
    }

    /// The scroll offset that has the thumb at this distance from the start of the track.
    pub fn offset_at(&self, at: f32) -> f32 {
        let free = self.track - self.thumb;
        if free > 0.0 { self.min + (at / free).clamp(0.0, 1.0) * (self.max - self.min) } else { self.min }
    }

    /// The part of the bar at a point. The bar is thin, so its margins are a part of it.
    fn part(&self, p: Point) -> Option<Part> {
        let across = (if self.vertical { p.x } else { p.y }) - self.cross;
        let along = self.along(p);
        let axis = usize::from(!self.vertical);
        if self.styled {
            if !(0.0..self.thickness).contains(&across) || !(0.0..self.full.1).contains(&(along + self.start - self.full.0)) {
                return None;
            }
            if let Some(i) = (0..4).find(|i| (0.0..self.buttons[*i]).contains(&(along - self.button_at(*i)))) {
                return Some(Part::Button(axis, BUTTONS[i]));
            }
            return Some(if (self.at..self.at + self.thumb).contains(&along) { Part::Thumb(axis) } else { Part::Track(axis) });
        }
        let margin = MARGIN * self.unit;
        if !(-margin..self.thickness + margin).contains(&across) || !(-margin..self.track + margin).contains(&along) {
            return None;
        }
        Some(if (self.at..self.at + self.thumb).contains(&along) { Part::Thumb(axis) } else { Part::Track(axis) })
    }
}

/// A part of a box. The number is the index in `Parts::bars`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Part {
    Thumb(usize),
    Track(usize),
    /// A button of a bar with a style of the page.
    Button(usize, Slot),
    Handle,
}

/// The parts of one box, for a point of the viewport.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Parts {
    /// The element, or `None` for the viewport.
    pub node: Option<NodeId>,
    /// The part that the user sees at the point.
    pub part: Option<Part>,
    /// The point in the coordinates of the fragment tree: without the transforms around the box.
    pub point: Point,
    /// The vertical bar and the horizontal bar.
    pub bars: [Option<Bar>; 2],
    /// The border box.
    pub rect: Rect,
    /// The width and the height of the borders and of the padding.
    pub edges: GSize,
    /// The resize handle is at the left side.
    pub left: bool,
    /// The sizes that the handle changes.
    pub axes: (bool, bool),
}

impl Parts {
    /// The part of a scroll bar at the point, for `:hover` and `:active`.
    pub fn hot(&self) -> Option<Hot> {
        let (axis, slot) = match self.part? {
            Part::Thumb(axis) => (axis, Slot::Thumb),
            Part::Track(axis) => {
                let bar = self.bars[axis].as_ref()?;
                (axis, if bar.along(self.point) < bar.at { Slot::Before } else { Slot::After })
            }
            Part::Button(axis, slot) => (axis, slot),
            Part::Handle => return None,
        };
        Some((self.node, axis, slot))
    }
}

/// The search for the parts in a hit test.
pub(super) struct PartSearch {
    /// `None`: the part at the point. `Some`: the parts of this box, also if the point is not in them.
    of: Option<Option<NodeId>>,
    pub(super) found: Option<Parts>,
}

impl PartSearch {
    /// The builder found a fragment at the point: it is above each part that the search found before.
    pub(super) fn cover(&mut self) {
        if self.of.is_none() {
            self.found = None;
        }
    }
}

/// Finds the part of a box that the user sees at a point of the viewport. With `of`, the result has the parts of
/// that box (`None` is the viewport) and the place of the point, which can be out of the box.
pub(crate) fn find_parts<'f>(root: &'f Fragment, input: &'f PaintInput<'f>, x: f32, y: f32, of: Option<Option<NodeId>>) -> Option<Parts> {
    let mut state = HitState::new(root, input, x, y);
    state.parts = Some(PartSearch { of, found: None });
    super::run_hit(root, input, state)?.parts?.found
}

impl Builder<'_> {
    /// Paints the scroll bars and the resize handle of a box, or finds them for a hit test. `pos` is the page
    /// position of `f`.
    pub(super) fn parts(&mut self, f: &Fragment, pos: Point) {
        let Some(b) = f.as_box() else { return };
        let viewport = b.role == "viewport";
        // Most boxes end here: a box that does not clip its content has no parts.
        if b.inline || !(viewport || (b.style.scrolls() && b.style.visibility == Visibility::Visible)) {
            return;
        }
        if self.late_parts.contains(&(f as *const Fragment)) {
            return;
        }
        // The user does not operate the parts of an inert box. The viewport scrolls under a modal dialog.
        if !viewport && self.hit.as_mut().is_some_and(|h| h.parts.is_some() && h.is_inert(self.input.dom, f)) {
            return;
        }
        if let Some(h) = &self.hit {
            let Some(search) = &h.parts else { return };
            let node = if viewport { None } else { b.node };
            let point = match search.of {
                Some(of) if of != node || (node.is_none() && !viewport) => return,
                Some(_) => h.points.last().copied().flatten(),
                None => h.point(),
            };
            let Some(point) = point else { return };
            let found = self.parts_of(f, pos, node, point);
            if let Some(search) = self.hit.as_mut().and_then(|h| h.parts.as_mut()) {
                if search.of.is_some() || found.part.is_some() {
                    search.found = Some(found);
                }
            }
            return;
        }
        let axes = self.handle_axes(b);
        let bars = if self.input.scrollbars { self.bars(f, pos, axes.is_some()) } else { [None; 2] };
        let look = if b.inline { None } else { self.look_of(b) };
        if bars.iter().any(Option::is_some) {
            match look.as_deref().filter(|_| bars.iter().flatten().all(|b| b.styled)) {
                Some(look) => self.paint_styled(look, &bars),
                None => self.paint_bars(f, &bars),
            }
        }
        if axes.is_some() {
            let corner = handle_rect(f, pos);
            if let Some(style) = look.as_ref().and_then(|l| l.resizer.clone()) {
                return self.styled_part(&style, corner);
            }
            // Two lines from the bottom side to the other side, as in Chrome.
            let color = if b.style.inherited.dark { Color::rgba(255, 255, 255, 150) } else { Color::rgba(0, 0, 0, 150) };
            let left = b.style.direction == Direction::Rtl;
            let x = |d: f32| if left { corner.x + d } else { corner.right() - d };
            for d in [9.5, 5.5] {
                let (from, to) = (Point::new(x(d), corner.bottom() - 2.0), Point::new(x(2.0), corner.bottom() - d));
                self.items.push(DisplayItem::Line { from, to, width: 1.0, color, style: BorderStyle::Solid });
            }
        }
    }

    fn parts_of(&self, f: &Fragment, pos: Point, node: Option<NodeId>, point: Point) -> Parts {
        let rect = Rect::new(pos.x, pos.y, f.rect.width, f.rect.height);
        let mut out = Parts { node, part: None, point, bars: [None; 2], rect, edges: GSize::new(0.0, 0.0), left: false, axes: (false, false) };
        let Some(b) = f.as_box() else { return out };
        let axes = self.handle_axes(b);
        if self.input.scrollbars {
            out.bars = self.bars(f, pos, axes.is_some());
        }
        if let Some(axes) = axes {
            let inner = rect.inset(&b.border).inset(&b.padding);
            out.edges = GSize::new(rect.width - inner.width, rect.height - inner.height);
            (out.axes, out.left) = (axes, b.style.direction == Direction::Rtl);
            if handle_rect(f, pos).contains(point.x, point.y) {
                out.part = Some(Part::Handle);
                return out;
            }
        }
        // The horizontal bar is above the vertical bar.
        out.part = out.bars.iter().rev().flatten().find_map(|bar| bar.part(point));
        out
    }

    /// The sizes of a box that its resize handle changes. `None`: the box has no handle. `resize` applies to a scroll
    /// container (CSS UI 4, section 5.1), and not to an `input` element, as in Chrome.
    fn handle_axes(&self, b: &BoxFrag) -> Option<(bool, bool)> {
        let scrolls = |o: Overflow| !matches!(o, Overflow::Visible | Overflow::Clip);
        if b.style.resize == Resize::None || !(scrolls(b.style.overflow_x) || scrolls(b.style.overflow_y)) || !matches!(b.content, BoxContent::None) {
            return None;
        }
        b.node.filter(|n| !self.input.dom.is_html(*n, "input"))?;
        Some(b.style.resize.axes(crate::writing::Mode::of(b.style.writing_mode)))
    }

    /// The styles of the page for the parts of the box.
    fn look_of(&self, b: &BoxFrag) -> Option<std::rc::Rc<Look>> {
        let owner = if b.role == "viewport" { None } else { Some(b.node?) };
        self.input.looks.get(owner).cloned()
    }

    /// Paints the scroll bars with the styles of the page (`crate::bars`).
    fn paint_styled(&mut self, look: &Look, bars: &[Option<Bar>; 2]) {
        for (axis, bar) in bars.iter().enumerate() {
            let Some(bar) = bar else { continue };
            for slot in Slot::ALL {
                if let Some(style) = look.style(axis, slot) {
                    self.styled_part(style, bar.slot_rect(slot));
                }
            }
        }
        if let ([Some(v), Some(h)], Some(style)) = (bars, &look.corner) {
            let (v, h) = (v.slot_rect(Slot::Bar), h.slot_rect(Slot::Bar));
            self.styled_part(style, Rect::new(v.x, h.y, v.width, h.height));
        }
    }

    /// Paints the decorations of a part of a scroll bar.
    fn styled_part(&mut self, style: &std::rc::Rc<ComputedStyle>, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        let b = BoxFrag {
            style: style.clone(),
            node: None,
            border: style.border_widths(),
            padding: Edges::default(),
            margin: Edges::default(),
            inset: Edges::default(),
            content: BoxContent::None,
            inline: false,
            first_baseline: None,
            last_baseline: None, end_baseline: None,
            overflow: Rect::default(),
            sticky: Default::default(),
            flow: Default::default(),
            order: 0,
            slice: None,
            role: "scrollbar",
        };
        let f = Fragment::new_box(Rect::new(0.0, 0.0, rect.width, rect.height), b);
        self.decorations(&f, Point::new(rect.x, rect.y));
    }

    /// The elements that give the properties of the scroll bars. For the viewport: the root element and `body`.
    fn owners(&self, f: &Fragment) -> Vec<NodeId> {
        let Some(b) = f.as_box() else { return Vec::new() };
        if b.role != "viewport" {
            return b.node.into_iter().collect();
        }
        let dom = self.input.dom;
        let root = dom.root_element();
        let body = root.and_then(|r| dom.children(r).find(|c| dom.is_html(*c, "body")));
        root.into_iter().chain(body).collect()
    }

    /// The vertical scroll bar and the horizontal scroll bar of a box.
    ///
    /// A scroll bar is above the content of its box and takes no space in layout. An axis with `overflow: scroll`
    /// always has a track and a thumb. An axis with `overflow: auto` has a thumb if the content is larger than the box.
    /// The length of the thumb is the part of the content that shows, and its place is the scroll offset.
    fn bars(&self, f: &Fragment, pos: Point, handle: bool) -> [Option<Bar>; 2] {
        let none = [None; 2];
        let Some(b) = f.as_box() else { return none };
        let dom = self.input.dom;
        let (client, range): (Rect, ScrollRange) = if b.role == "viewport" {
            // The bars have the range of the two viewports.
            let (layout, view) = (self.input.viewport, self.input.view.rect);
            let mut range = viewport_range(f, layout);
            range.max = Point::new(range.max.x + (layout.width - view.width).max(0.0), range.max.y + (layout.height - view.height).max(0.0));
            (view, range)
        } else {
            let Some(range) = range_of(f, self.input) else { return none };
            // The text of an `input` has no scroll bar, as in Chrome.
            if b.node.is_some_and(|n| dom.is_html(n, "input")) {
                return none;
            }
            // The viewport shows the `overflow` of the root element, or of `body` if the root has `visible`.
            let root = dom.root_element();
            let root_visible = root.and_then(|r| dom.style(r)).is_some_and(|s| !s.clips_overflow());
            let to_viewport = b.node.is_some_and(|n| Some(n) == root || (root_visible && dom.is_html(n, "body")));
            if to_viewport {
                return none;
            }
            // The bars with a style of the page have their space next to the padding box.
            let p = Rect::new(0.0, 0.0, f.rect.width, f.rect.height).inset(&b.own_border());
            (p.translate(pos.x, pos.y), range)
        };
        // The place of the thumb is the distance from the smallest offset.
        let max = range.size();
        if client.is_empty() {
            return none;
        }
        let (mut overflow_x, mut overflow_y) = (b.style.overflow_x, b.style.overflow_y);
        let unit = if b.role == "viewport" { 1.0 / self.input.view.scale } else { 1.0 };
        let margin = MARGIN * unit;
        let mut thickness = 6.0 * unit;
        let (mut hide_x, mut hide_y) = (false, false);
        for (i, n) in self.owners(f).iter().enumerate() {
            if let Some(s) = dom.style(*n) {
                if b.role == "viewport" && (i == 0 || overflow_x == Overflow::Visible && overflow_y == Overflow::Visible) {
                    // The viewport takes `overflow` from the root element, or from `body` if the root has `visible`.
                    (overflow_x, overflow_y) = (s.overflow_x, s.overflow_y);
                }
                match s.scrollbar_width {
                    ScrollbarWidth::None => (hide_x, hide_y) = (true, true),
                    ScrollbarWidth::Thin => thickness = 4.0 * unit,
                    ScrollbarWidth::Auto => {}
                }
            }
            if let Some(s) = dom.pseudo_style(*n, Pseudo::Scrollbar) {
                let none = s.display == Display::None;
                hide_y |= none || s.width == Size::ZERO;
                hide_x |= none || s.height == Size::ZERO;
            }
        }
        if b.role == "viewport" {
            let auto = |o: Overflow| if o == Overflow::Visible { Overflow::Auto } else { o };
            (overflow_x, overflow_y) = (auto(overflow_x), auto(overflow_y));
        }
        let mut scroll = self.scroll_of(f);
        if b.role == "viewport" {
            scroll = Point::new(scroll.x + client.x, scroll.y + client.y);
        }
        if let Some(look) = self.look_of(b).filter(|l| l.size[0].is_some()) {
            let shows = |o: Overflow, max: f32| o == Overflow::Scroll || (o == Overflow::Auto && max > 0.5);
            let shown = [shows(overflow_y, max.y), shows(overflow_x, max.x)];
            let port = if b.role == "viewport" { client } else { f.padding_box() };
            return styled_bars(&look, client, port, shown, (range, scroll), unit, handle, b.style.direction == Direction::Rtl);
        }
        let shows = |o: Overflow, max: f32, hide: bool| !hide && (o == Overflow::Scroll || (o == Overflow::Auto && max > 0.5));
        let show_x = shows(overflow_x, max.x, hide_x);
        let show_y = shows(overflow_y, max.y, hide_y);
        // The two bars do not overlap in the corner, and they leave the resize handle free.
        let left_handle = handle && b.style.direction == Direction::Rtl;
        let both = if show_x && show_y { thickness + margin } else { 0.0 };
        let corner = |handle: bool| if handle { both.max(HANDLE - MARGIN) } else { both };
        let bar = |vertical: bool, overflow: Overflow| {
            let (start, view, min, max, offset, cross) = if vertical {
                (client.y, client.height, range.min.y, range.max.y, scroll.y, client.right())
            } else {
                (client.x, client.width, range.min.x, range.max.x, scroll.x, client.bottom())
            };
            // The vertical bar is at the right side, also if the handle is at the left side.
            let (before, after) = match (vertical, left_handle) {
                (false, true) => (HANDLE - MARGIN, both),
                (true, true) => (0.0, both),
                _ => (0.0, corner(handle)),
            };
            let track = view - 2.0 * margin - before - after;
            if track <= 0.0 {
                return None;
            }
            let size = max - min;
            let thumb = (track * view / (view + size)).max(MIN_THUMB * unit).min(track);
            let at = if size > 0.0 { (track - thumb) * ((offset - min) / size).clamp(0.0, 1.0) } else { 0.0 };
            let (start, cross) = (start + margin + before, cross - margin - thickness);
            Some(Bar { vertical, track_shows: overflow == Overflow::Scroll, start, track, cross, thickness, unit, at, thumb, view, min, max, styled: false, full: (start, track), buttons: [0.0; 4] })
        };
        [show_y.then(|| bar(true, overflow_y)).flatten(), show_x.then(|| bar(false, overflow_x)).flatten()]
    }

    fn paint_bars(&mut self, f: &Fragment, bars: &[Option<Bar>; 2]) {
        let owner = self.owners(f).first().and_then(|n| self.input.dom.style(*n));
        let dark = owner.is_some_and(|s| s.inherited.dark);
        let own = owner.and_then(|s| s.inherited.text.scrollbar_color.0.as_ref().map(|c| (c[0].resolve(s.color), c[1].resolve(s.color))));
        let usual = if dark { Color::rgba(160, 160, 160, 170) } else { Color::rgba(96, 96, 96, 170) };
        let (thumb, track) = own.unwrap_or((usual, Color::rgba(128, 128, 128, 40)));
        for bar in bars.iter().flatten() {
            let radii = Radii([(bar.thickness / 2.0, bar.thickness / 2.0); 4]);
            if (bar.track_shows || own.is_some()) && !track.is_transparent() {
                self.items.push(DisplayItem::Rect { rect: bar.rect(0.0, bar.track), color: track, radii });
            }
            if !thumb.is_transparent() {
                self.items.push(DisplayItem::Rect { rect: bar.rect(bar.at, bar.thumb), color: thumb, radii });
            }
        }
    }
}

/// The scroll bars with the styles of the page. `client` is the box in its borders: the bars are at its edges. `port` is the
/// part that shows the content.
#[allow(clippy::too_many_arguments)]
fn styled_bars(look: &Look, client: Rect, port: Rect, shown: [bool; 2], (range, scroll): (ScrollRange, Point), unit: f32, handle: bool, rtl: bool) -> [Option<Bar>; 2] {
    let size = look.size.map(|s| s.unwrap_or(0.0) * unit);
    let shown = [shown[0] && size[0] > 0.0, shown[1] && size[1] > 0.0];
    let mut out = [None; 2];
    for axis in [0, 1] {
        let vertical = axis == 0;
        if !shown[axis] {
            continue;
        }
        let (mut start, mut length, view, min, max, offset) = if vertical {
            (client.y, client.height, port.height, range.min.y, range.max.y, scroll.y)
        } else {
            (client.x, client.width, port.width, range.min.x, range.max.x, scroll.x)
        };
        // The corner has the other bar or the resize handle.
        let corner = if shown[1 - axis] { size[1 - axis] } else if handle { HANDLE * unit } else { 0.0 };
        length -= corner;
        if !vertical && rtl {
            start += corner;
        }
        if length <= 0.0 {
            continue;
        }
        let full = (start, length);
        let part = |slot: Slot| look.length(axis, slot, length / unit) * unit;
        let mut buttons = BUTTONS.map(part);
        let sum: f32 = buttons.iter().sum();
        if sum > length {
            // Buttons that do not fit get smaller, and there is no track.
            buttons = buttons.map(|b| b * length / sum);
        }
        let margins = look.style(axis, Slot::Track).map_or([0.0; 2], |s| {
            let m = s.margin(length);
            if vertical { [m.top, m.bottom] } else { [m.left, m.right] }
        });
        start += buttons[0] + buttons[1] + margins[0] * unit;
        let track = (length - buttons.iter().sum::<f32>() - (margins[0] + margins[1]) * unit).max(0.0);
        let room = max - min;
        let mut thumb = 0.0;
        if room > 0.0 && view > 0.0 {
            thumb = (track * view / (view + room)).round().max(part(Slot::Thumb));
        }
        // A thumb that does not fit does not show, as in Chrome.
        if thumb > track {
            thumb = 0.0;
        }
        let at = if room > 0.0 { (track - thumb) * ((offset - min) / room).clamp(0.0, 1.0) } else { 0.0 };
        let cross = match (vertical, rtl) {
            (true, true) => client.x,
            (true, false) => client.right() - size[0],
            (false, _) => client.bottom() - size[1],
        };
        out[axis] = Some(Bar { vertical, track_shows: true, start, track, cross, thickness: size[axis], unit, at, thumb, view, min, max, styled: true, full, buttons });
    }
    out
}

/// The resize handle is in the corner of the padding box at the bottom side and at the end side.
fn handle_rect(f: &Fragment, pos: Point) -> Rect {
    let p = f.padding_box().translate(pos.x, pos.y);
    let left = f.as_box().is_some_and(|b| b.style.direction == Direction::Rtl);
    Rect::new(if left { p.x } else { p.right() - HANDLE }, p.bottom() - HANDLE, HANDLE, HANDLE)
}
