//! The entries of the performance timeline about the paint and the input of a document (docs/browser-design.md, section 9,
//! "The metrics of a page"): Paint Timing, Largest Contentful Paint, Layout Instability, and Event Timing. The bindings
//! (`js/common.js`) have the interfaces, the observers, and the buffers.
//!
//! `Page::pump` makes a display list, and the host takes it with `Page::display_list`. The time of the paint is the time at
//! which the host took it. Until then, `Metrics::frame` has the facts of the paint. A newer list that the host did not take
//! replaces them.

use crate::dom::{self, Dom, DomTree, NodeId};
use crate::geom::{Point, Rect};
use crate::layout::fragment::{BoxContent, BoxFrag, FragKind, Fragment, TextFrag};
use crate::layout::tree::ImageInfo;
use crate::page::Core;
use crate::paint::build::Map;
use crate::script_time::whole_steps;
use crate::style::{BgImage, ComputedStyle, Contain, Direction, ObjectFit, Overflow, Position, Visibility};
use std::collections::{HashMap, HashSet};

/// The events with entries (Event Timing, section 3.1, "Events exposed"), in the order of `performance.eventCounts` of Chrome.
pub(crate) const EVENTS: [&str; 36] = [
    "pointerdown", "touchend", "input", "keydown", "mouseleave", "mouseenter", "drop", "beforeinput", "pointerenter", "dragend", "pointercancel", "compositionupdate",
    "mousedown", "dragleave", "dragover", "mouseup", "pointerover", "lostpointercapture", "mouseover", "gotpointercapture", "dblclick", "keyup", "keypress", "pointerup",
    "compositionstart", "auxclick", "dragstart", "touchstart", "compositionend", "pointerout", "dragenter", "touchcancel", "click", "contextmenu", "mouseout", "pointerleave",
];

/// The flag of a node whose text was in a paint (`dom::metrics`).
const PAINTED: u8 = 1;
/// The flag of a node that `Metrics::places` has. Another node can get the identity of a node that went away.
const PLACED: u8 = 2;

/// The distance in pixels that counts as a shift (Layout Instability, section 2.1).
const MOVED: f32 = 3.0;
/// The time in milliseconds after an input in which a shift has `hadRecentInput`.
const RECENT_INPUT: f64 = 500.0;
/// The largest number of entries of a type that wait for the bindings.
const WAITING: usize = 150;
/// The largest number of images that the search for the largest content knows. Above it the search ends.
const MAX_IMAGES: usize = 10_000;
/// The duration of an event whose entry the page keeps without an observer.
pub(crate) const SLOW_EVENT: f64 = 104.0;
/// An image with fewer bits for each pixel is a placeholder (Largest Contentful Paint, section 4.3).
const LEAST_BITS: f32 = 0.05;
/// The step in milliseconds of the paint time of an image that the document must not read (Paint Timing, "coarsen").
const FOREIGN_STEP: f64 = 4.0;

/// The place of a box or of a text at the last paint.
#[derive(Clone, Copy)]
struct Place {
    /// The left corner in the layout. A box that only gets another width does not shift, also from right to left.
    corner: Point,
    /// The start corner in the layout, and in the viewport. Neither has a transform.
    layout: Point,
    view: Point,
    /// What shows of it in the viewport.
    shown: Rect,
}

pub(crate) struct Source {
    pub node: Option<NodeId>,
    pub before: Rect,
    pub after: Rect,
}

pub(crate) struct Largest {
    pub node: Option<NodeId>,
    pub size: f32,
    /// The time at which the image was complete, its URL, and if the document must not read it.
    pub image: Option<(f64, String, bool)>,
}

#[derive(Default)]
struct Frame {
    number: u64,
    paint: f64,
    painted: bool,
    contentful: bool,
    texts: Vec<NodeId>,
    images: Vec<(NodeId, u32)>,
    largest: Option<Largest>,
    shift: Option<(f32, Vec<Source>)>,
    places: HashMap<NodeId, Place>,
}

struct EventRecord {
    event: usize,
    start: f64,
    begin: f64,
    finish: f64,
    cancelable: bool,
    target: Option<NodeId>,
    interaction: u32,
    /// A `pointerdown` event whose `pointerup` event did not come: it can be the start of a scroll.
    held: bool,
    /// The paint that shows the result of the event. 0: the pump that comes next decides.
    paint: u64,
    shown: Option<f64>,
}

/// An entry for the bindings. The times are times of `Core::now`.
pub(crate) enum Entry {
    Paint { contentful: bool, paint: f64, presentation: f64 },
    Largest { paint: f64, presentation: f64, largest: Largest },
    Shift { time: f64, value: f32, recent: bool, last_input: f64, sources: Vec<Source> },
    Event { first: bool, event: usize, start: f64, duration: f64, begin: f64, finish: f64, cancelable: bool, target: Option<NodeId>, interaction: u32 },
}

impl Entry {
    /// The bit of the type in `Metrics::watched`: `paint`, `largest-contentful-paint`, `layout-shift`, `event`, `first-input`.
    fn bit(&self) -> u8 {
        match self {
            Entry::Paint { .. } => 1,
            Entry::Largest { .. } => 2,
            Entry::Shift { .. } => SHIFTS,
            Entry::Event { first: false, .. } => 8,
            Entry::Event { first: true, .. } => 16,
        }
    }

    fn nodes(&mut self) -> Vec<&mut Option<NodeId>> {
        match self {
            Entry::Paint { .. } => Vec::new(),
            Entry::Largest { largest, .. } => vec![&mut largest.node],
            Entry::Shift { sources, .. } => sources.iter_mut().map(|s| &mut s.node).collect(),
            Entry::Event { target, .. } => vec![target],
        }
    }
}

const SHIFTS: u8 = 4;

/// The metrics of one document.
pub(crate) struct Metrics {
    /// The page made a new display list for the document, or changed it.
    pub changed: bool,
    /// The types that an observer wants (`Entry::bit`), and the shortest duration of an event for an observer.
    watched: u8,
    least: f64,
    first_paint: bool,
    first_contentful: bool,
    /// An input of the user ends the search for the largest content.
    largest_ended: bool,
    largest: f32,
    /// The images that were in a paint, and the time of the load and the bytes of each image of the document.
    images: HashSet<(NodeId, u32)>,
    files: HashMap<u32, (f64, usize)>,
    /// The places of the boxes at the last paint, while an observer wants the layout shifts.
    places: HashMap<NodeId, Place>,
    places_charge: Option<crate::budget::Charge>,
    last_input: Option<f64>,
    /// The paint that the host did not take.
    frame: Option<Box<Frame>>,
    /// The state of the document at the last search (`Core::paint_state`).
    seen: Option<(u64, u64, u64)>,
    /// The layout, the images, and the scroll offsets at the last search (`Core::walk_state`).
    walked: Option<(u64, u64, u64, Point)>,
    /// A new style without a layout changed a fact that the search reads (`reads_change`), after the last search.
    pub restyled: bool,
    events: Vec<EventRecord>,
    counts: [u32; EVENTS.len()],
    interactions: u32,
    /// The interaction of the pointer whose `click` event can come, and of the last key.
    pointer: u32,
    key: u32,
    first_input: bool,
    done: Vec<Entry>,
}

impl Default for Metrics {
    fn default() -> Metrics {
        Metrics {
            changed: false,
            watched: 0,
            least: f64::INFINITY,
            first_paint: false,
            first_contentful: false,
            largest_ended: false,
            largest: 0.0,
            images: HashSet::new(),
            files: HashMap::new(),
            places: HashMap::new(),
            places_charge: None,
            last_input: None,
            frame: None,
            seen: None,
            walked: None,
            restyled: false,
            events: Vec::new(),
            counts: [0; EVENTS.len()],
            interactions: 0,
            pointer: 0,
            key: 0,
            first_input: false,
            done: Vec::new(),
        }
    }
}

/// The paints of the page and the last one that the host took. All documents share it.
#[derive(Default)]
pub(crate) struct Presented {
    made: u64,
    taken: std::cell::Cell<(u64, f64)>,
    given: u64,
}

impl Presented {
    /// The host takes the display list of the last paint.
    pub(crate) fn take(&self, time: &crate::script_time::ScriptTime) {
        if self.taken.get().0 != self.made {
            self.taken.set((self.made, time.now_ms()));
        }
    }
}

impl Metrics {
    /// The bindings want the entries of these types. `least` is the shortest duration of an event.
    pub(crate) fn watch(&mut self, types: u8, least: f64) {
        self.watched = types;
        self.least = least;
        if types & SHIFTS == 0 {
            self.places = HashMap::new();
            self.places_charge = None;
        }
    }

    pub(crate) fn counts(&self) -> &[u32] {
        &self.counts
    }

    pub(crate) fn interactions(&self) -> u32 {
        self.interactions
    }

    pub(crate) fn take(&mut self) -> Vec<Entry> {
        std::mem::take(&mut self.done)
    }

    /// True if an observer waits for an entry that is there.
    pub(crate) fn due(&self) -> bool {
        self.watched != 0 && self.done.iter().any(|e| e.bit() & self.watched != 0)
    }

    fn push(&mut self, entry: Entry) {
        let bit = entry.bit();
        if self.done.iter().filter(|e| e.bit() == bit).count() < WAITING {
            self.done.push(entry);
        }
    }

    /// An image of the document is complete.
    pub(crate) fn image(&mut self, id: u32, bytes: usize, now: f64) {
        if !self.largest_ended {
            self.files.insert(id, (now, bytes));
            if self.files.len() > MAX_IMAGES {
                self.end_largest();
            }
        }
    }

    /// The user did something that can change the layout.
    pub(crate) fn note_input(&mut self, now: f64) {
        self.last_input = Some(now);
    }

    /// The user scrolled, or an input event of the user came: the next content is not a part of the load.
    pub(crate) fn end_largest(&mut self) {
        self.largest_ended = true;
        self.images = HashSet::new();
        self.files = HashMap::new();
    }

    /// The nodes that the page holds for the entries.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        let of_entries = self.done.iter().flat_map(|e| match e {
            Entry::Paint { .. } => Vec::new(),
            Entry::Largest { largest, .. } => largest.node.into_iter().collect(),
            Entry::Shift { sources, .. } => sources.iter().filter_map(|s| s.node).collect(),
            Entry::Event { target, .. } => target.iter().copied().collect::<Vec<_>>(),
        });
        let frame = self.frame.iter().flat_map(|f| f.largest.iter().filter_map(|l| l.node).chain(f.shift.iter().flat_map(|s| s.1.iter().filter_map(|s| s.node))));
        of_entries.chain(self.events.iter().filter_map(|e| e.target)).chain(frame)
    }

    /// A script removed nodes: an entry shows no node that is not in the document. No part keeps the identity of one.
    pub(crate) fn forget(&mut self, gone: &impl Fn(&NodeId) -> bool) {
        let clear = |n: &mut Option<NodeId>| {
            if n.as_ref().is_some_and(gone) {
                *n = None;
            }
        };
        self.done.iter_mut().flat_map(Entry::nodes).for_each(clear);
        self.events.iter_mut().map(|e| &mut e.target).for_each(clear);
        if let Some(f) = &mut self.frame {
            f.largest.iter_mut().map(|l| &mut l.node).for_each(clear);
            f.shift.iter_mut().flat_map(|s| &mut s.1).map(|s| &mut s.node).for_each(clear);
            f.texts.retain(|n| !gone(n));
            f.images.retain(|(n, _)| !gone(n));
            f.places.retain(|n, _| !gone(n));
        }
        self.images.retain(|(n, _)| !gone(n));
    }

    /// An event of the user had its listeners (Event Timing, "finalize event timing").
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn event(&mut self, event: usize, start: f64, begin: f64, finish: f64, cancelable: bool, target: Option<NodeId>) {
        let name = EVENTS[event];
        self.counts[event] = self.counts[event].saturating_add(1);
        let mut interaction = 0;
        match name {
            "pointerdown" | "pointercancel" => {
                self.pointer = 0;
                self.release(0);
            }
            "pointerup" => {
                if self.events.iter().any(|e| e.held) {
                    self.pointer = self.interact();
                    self.release(self.pointer);
                }
                interaction = self.pointer;
            }
            "click" => interaction = std::mem::take(&mut self.pointer),
            "keydown" => {
                self.pointer = 0;
                self.key = self.interact();
                interaction = self.key;
            }
            "keyup" => interaction = std::mem::take(&mut self.key),
            _ => {}
        }
        if matches!(name, "pointerdown" | "mousedown" | "keydown" | "touchstart" | "touchend" | "pointerup" | "mouseup" | "click") {
            self.note_input(begin);
        }
        if matches!(name, "pointerdown" | "mousedown" | "keydown" | "touchstart") && !self.largest_ended {
            self.end_largest();
        }
        if self.events.len() >= WAITING {
            // The host takes no display list. The oldest event gets the time of now.
            let mut old = self.events.remove(0);
            old.shown.get_or_insert(finish);
            self.finish_event(old);
        }
        self.events.push(EventRecord { event, start, begin, finish, cancelable, target, interaction, held: name == "pointerdown", paint: 0, shown: None });
    }

    fn interact(&mut self) -> u32 {
        self.interactions += 1;
        // A script must not use the number as a count (Event Timing, "increase interaction count").
        393 + self.interactions.wrapping_mul(7)
    }

    fn release(&mut self, interaction: u32) {
        for e in self.events.iter_mut().filter(|e| e.held) {
            (e.held, e.interaction) = (false, interaction);
        }
    }

    fn finish_event(&mut self, e: EventRecord) {
        // The duration has a precision of 8 ms (Event Timing, section 4).
        let duration = ((e.shown.unwrap_or(e.finish) - e.start).max(0.0) / 8.0).round() * 8.0;
        let entry = |first| Entry::Event { first, event: e.event, start: e.start, duration, begin: e.begin, finish: e.finish, cancelable: e.cancelable, target: e.target, interaction: e.interaction };
        if e.interaction != 0 && !std::mem::replace(&mut self.first_input, true) {
            self.push(entry(true));
        }
        if duration >= SLOW_EVENT || (self.watched & 8 != 0 && duration >= self.least) {
            self.push(entry(false));
        }
    }

    fn finish_events(&mut self) {
        let (ready, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut self.events).into_iter().partition(|e| !e.held && e.shown.is_some());
        self.events = wait;
        for e in ready {
            self.finish_event(e);
        }
    }
}

impl Core {
    /// What the search of the last paint read: the layout, the styles, and the images.
    fn paint_state(&self) -> (u64, u64, u64) {
        (self.layout_count, self.style_version, self.metrics.files.len() as u64)
    }

    /// What the search reads besides the styles: the layout, the images, and the scroll offsets.
    fn walk_state(&self) -> (u64, u64, u64, Point) {
        (self.layout_count, self.metrics.files.len() as u64, self.scroll_moves, self.scroll)
    }

    /// The host took the paint: its facts become entries.
    pub(crate) fn give_frame(&mut self, dom: &mut Dom) {
        let (taken, ms) = self.presented.taken.get();
        let at = whole_steps(ms - self.time_origin());
        for e in self.metrics.events.iter_mut().filter(|e| e.paint != 0 && e.paint <= taken && e.shown.is_none()) {
            e.shown = Some(at);
        }
        self.metrics.finish_events();
        if self.metrics.frame.as_ref().is_none_or(|f| f.number > taken) {
            return;
        }
        let Some(frame) = self.metrics.frame.take() else { return };
        let m = &mut self.metrics;
        for (new, seen, contentful) in [(frame.painted, &mut m.first_paint, false), (frame.contentful, &mut m.first_contentful, true)] {
            if new && !std::mem::replace(seen, true) {
                m.done.push(Entry::Paint { contentful, paint: frame.paint, presentation: at });
            }
        }
        for n in &frame.texts {
            dom::set_metrics(dom, *n, PAINTED);
        }
        if !m.largest_ended {
            m.images.extend(frame.images);
            if m.images.len() > MAX_IMAGES {
                m.end_largest();
            }
        }
        if let Some(largest) = frame.largest {
            m.largest = largest.size;
            let coarse = |t: f64| if largest.image.as_ref().is_some_and(|i| i.2) { (t / FOREIGN_STEP).ceil() * FOREIGN_STEP } else { t };
            m.push(Entry::Largest { paint: coarse(frame.paint), presentation: coarse(at), largest });
        }
        if let Some((value, sources)) = frame.shift {
            let last_input = m.last_input.unwrap_or(0.0);
            let recent = m.last_input.is_some_and(|t| frame.paint - t < RECENT_INPUT);
            m.push(Entry::Shift { time: frame.paint, value, recent, last_input, sources });
        }
        if m.watched & SHIFTS != 0 {
            self.keep_places(dom, frame.places);
        }
    }

    /// The observers want the entries of `types`. A new observer of layout shifts compares the next paint with the boxes of now.
    /// The result is the work.
    pub(crate) fn watch_metrics(&mut self, dom: &mut Dom, types: u8, least: f64) -> usize {
        let starts = types & !self.metrics.watched & SHIFTS != 0;
        self.metrics.watch(types, least);
        let Some(root) = self.fragment.as_ref().filter(|_| starts) else { return 0 };
        let mut search = Search::new(self, dom);
        search.largest = false;
        search.run(root);
        let places = search.places;
        let work = places.len();
        self.keep_places(dom, places);
        work
    }

    fn keep_places(&mut self, dom: &mut Dom, places: HashMap<NodeId, Place>) {
        for n in places.keys() {
            dom::set_metrics(dom, *n, PLACED);
        }
        let bytes = places.capacity() * (std::mem::size_of::<(NodeId, Place)>() + 1);
        self.metrics.places_charge = Some(crate::budget::Charge::force(&self.layout_held, bytes, crate::frames::foreign_core(dom, self)));
        self.metrics.places = places;
    }

    /// Examines the paint of this document. `painted`: this call of `pump` made a display list. `number` is its number.
    pub(crate) fn measure_paint(&mut self, dom: &Dom, painted: bool, number: u64) {
        let now = self.now();
        for e in self.metrics.events.iter_mut().filter(|e| e.paint == 0 && e.shown.is_none()) {
            if painted {
                e.paint = number;
            } else {
                // The event changed nothing that the user sees.
                e.shown = Some(now);
            }
        }
        self.metrics.finish_events();
        if !std::mem::take(&mut self.metrics.changed) || !self.visible {
            return;
        }
        let m = &self.metrics;
        let shifts = m.watched & SHIFTS != 0;
        if m.first_contentful && m.largest_ended && !shifts {
            return;
        }
        // Without a new layout, a new style, and a new image, only a scroll can show new content.
        let state = self.paint_state();
        if !shifts && m.first_contentful && m.frame.is_none() && m.seen == Some(state) {
            return;
        }
        // Only new styles without a layout changed, and none changed a fact that the search reads: the search finds
        // what the last search found, and the host took that paint.
        let walk = self.walk_state();
        if !shifts && m.first_contentful && m.frame.is_none() && !m.restyled && m.walked == Some(walk) {
            self.metrics.seen = Some(state);
            return;
        }
        let Some(root) = &self.fragment else { return };
        let mut search = Search::new(self, dom);
        search.run(root);
        let Search { view, painted, contentful, texts, images, mut candidate, places, moved, .. } = search;
        let has_color = crate::paint::build::has_canvas_color(root, dom);
        for (n, rect) in &texts {
            let size = rect.width * rect.height;
            if size > candidate.as_ref().map_or(m.largest, |c: &Largest| c.size) {
                candidate = Some(Largest { node: Some(*n), size, image: None });
            }
        }
        let shift = layout_shift(moved, &view);
        let frame = Frame { number, paint: now, painted: painted || contentful || has_color, contentful, texts: texts.into_keys().collect(), images, largest: candidate, shift, places };
        self.metrics.frame = Some(Box::new(frame));
        self.metrics.seen = Some(state);
        self.metrics.walked = Some(walk);
        self.metrics.restyled = false;
    }
}

/// The walk over the fragment tree of one paint. It uses a list of work: a tree can be deep.
struct Search<'a> {
    core: &'a Core,
    dom: &'a Dom,
    view: Rect,
    largest: bool,
    shifts: bool,
    painted: bool,
    contentful: bool,
    /// The bounds of the new text of each block container.
    texts: HashMap<NodeId, Rect>,
    images: Vec<(NodeId, u32)>,
    candidate: Option<Largest>,
    places: HashMap<NodeId, Place>,
    moved: Vec<(NodeId, Place, Place)>,
}

#[derive(Clone)]
struct At {
    /// The origin of the children in the viewport and in the layout.
    view: Point,
    layout: Point,
    clip: Rect,
    map: Map,
    /// The nearest block container with an element, and its content in the viewport.
    block: Option<(NodeId, Rect)>,
    /// The block container moved since the last paint: its text moved with it.
    moved: bool,
    viewport: bool,
}

impl<'a> Search<'a> {
    fn new(core: &'a Core, dom: &'a Dom) -> Search<'a> {
        let m = &core.metrics;
        Search {
            core,
            dom,
            view: Rect::new(0.0, 0.0, core.viewport.width, core.viewport.height),
            largest: !m.largest_ended,
            shifts: m.watched & SHIFTS != 0,
            painted: false,
            contentful: false,
            texts: HashMap::new(),
            images: Vec::new(),
            candidate: None,
            places: HashMap::new(),
            moved: Vec::new(),
        }
    }

    fn run(&mut self, root: &'a Fragment) {
        crate::work::search();
        let start = At { view: Point::default(), layout: Point::default(), clip: self.view, map: Map::None, block: None, moved: false, viewport: false };
        // For each open fragment: the children that the walk did not see, and their state.
        let mut open = vec![(std::slice::from_ref(root).iter(), start)];
        while let Some((children, at)) = open.last_mut() {
            let Some(f) = children.next() else {
                open.pop();
                continue;
            };
            let inner = match &f.kind {
                // The children of a text are emphasis marks. They are not text of the document.
                FragKind::Text(t) => {
                    self.text(f, t, at);
                    continue;
                }
                FragKind::Line => At { view: Point::new(at.view.x + f.rect.x, at.view.y + f.rect.y), layout: Point::new(at.layout.x + f.rect.x, at.layout.y + f.rect.y), viewport: false, ..at.clone() },
                FragKind::Box(b) if at.viewport && b.style.position == Position::Fixed => {
                    // A fixed box does not scroll with the document.
                    let fixed = At { view: Point::default(), ..at.clone() };
                    let Some(inner) = self.enter(f, b, &fixed) else { continue };
                    inner
                }
                FragKind::Box(b) => {
                    let Some(inner) = self.enter(f, b, at) else { continue };
                    inner
                }
            };
            if !f.children.is_empty() {
                open.push((f.children.iter(), inner));
            }
        }
    }

    /// What a rectangle without a transform shows in the viewport.
    fn shown(&self, at: &At, rect: Rect) -> Rect {
        at.map.bounds(rect).intersect(&at.clip)
    }

    /// Reads a box. The result is the state for its children.
    fn enter(&mut self, f: &Fragment, b: &BoxFrag, at: &At) -> Option<At> {
        if b.sticky.is_hidden() || b.style.opacity <= 0.0 {
            return None;
        }
        let style = &b.style;
        let origin = f.origin();
        let rect = Rect::new(at.view.x + origin.x, at.view.y + origin.y, f.rect.width, f.rect.height);
        let layout = Point::new(at.layout.x + f.rect.x, at.layout.y + f.rect.y);
        let mut inner = At { view: Point::new(rect.x, rect.y), layout, viewport: b.role == "viewport", ..at.clone() };
        inner.map = std::mem::take(&mut inner.map).enter(style, &rect, b.around(), None);
        let visible = style.visibility == Visibility::Visible;
        let content = rect.inset(&b.border).inset(&b.padding);
        if visible && !inner.viewport {
            let decorated = decorated(b);
            self.painted |= decorated || !matches!(b.content, BoxContent::None | BoxContent::Canvas);
            self.replaced(b, &inner, rect, content);
            // Chrome does not count a drawing in a line.
            let drawing = matches!(b.content, BoxContent::Svg) && style.display.is_inline_box();
            if let Some(n) = b.node.filter(|_| self.shifts && !b.inline && !drawing && (decorated || !f.children.is_empty() || !matches!(b.content, BoxContent::None))) {
                let end = if style.direction == Direction::Rtl { rect.width } else { 0.0 };
                let place = Place { corner: layout, layout: Point::new(layout.x + end, layout.y), view: Point::new(rect.x + end, rect.y), shown: self.shown(&inner, rect) };
                inner.moved = self.place(n, place);
            }
        }
        if !b.inline {
            if let Some(n) = b.node {
                inner.block = Some((n, rect));
            }
        }
        let contained = style.containment(b.inline).has(Contain::PAINT);
        if !b.inline && (style.clips_overflow() || contained) {
            const FAR: f32 = 1e7;
            let mut clip = rect.inset(&b.border);
            if !contained && style.overflow_x == Overflow::Visible {
                (clip.x, clip.width) = (-FAR, 2.0 * FAR);
            }
            if !contained && style.overflow_y == Overflow::Visible {
                (clip.y, clip.height) = (-FAR, 2.0 * FAR);
            }
            inner.clip = self.shown(&inner, clip);
        }
        let scroll = if inner.viewport { self.core.scroll } else { b.node.map(|n| self.dom.scroll_offset(n)).unwrap_or_default() };
        inner.view = Point::new(rect.x - scroll.x, rect.y - scroll.y);
        Some(inner)
    }

    /// The image, the drawing, or the text control in a box, and its background images.
    fn replaced(&mut self, b: &BoxFrag, at: &At, rect: Rect, content: Rect) {
        match b.content {
            BoxContent::Image(id, density) => {
                self.contentful = true;
                let Some(n) = b.node.filter(|_| self.largest) else { return };
                let Some((width, height)) = self.core.image_size(id) else { return };
                let (width, height) = (width as f32 / density, height as f32 / density);
                let drawn = fitted(b.style.object_fit, content, width, height);
                let (core, dom) = (self.core, self.dom);
                self.image(n, id.0, at, drawn, (width, height), || core.element_source(dom, n).map(|(url, _)| url).unwrap_or_default());
            }
            BoxContent::Svg => self.contentful = true,
            BoxContent::Canvas => self.contentful |= b.node.is_some_and(|n| crate::canvas::shown(self.dom, n).is_some() || crate::dom::media(self.dom, n).is_some_and(|e| !e.shows_poster())),
            _ => {
                if let Some(items) = b.node.and_then(|n| self.core.control_items.get(&n)) {
                    self.contentful |= items.iter().any(|i| matches!(i, crate::paint::DisplayItem::Text { text, .. } if !text.trim_ascii().is_empty()));
                }
            }
        }
        for image in b.style.background_image.0.iter() {
            let Some(url) = image.url() else { continue };
            let Some((url, ImageInfo { id, width, height, .. })) = self.core.style_image(url) else { continue };
            self.contentful = true;
            if let Some(n) = b.node.filter(|_| self.largest) {
                self.image(n, id.0, at, rect, (width as f32, height as f32), || url);
            }
        }
    }

    /// An image at `rect` without its transform. `natural` is its size in CSS pixels.
    fn image(&mut self, n: NodeId, id: u32, at: &At, rect: Rect, natural: (f32, f32), url: impl FnOnce() -> String) {
        let shown = self.shown(at, rect);
        if shown.is_empty() || self.core.metrics.images.contains(&(n, id)) {
            return;
        }
        self.images.push((n, id));
        // An image behind the full page is a background.
        let covers = shown.width >= self.view.width && shown.height >= self.view.height;
        let full = at.map.bounds(rect);
        let full = full.width * full.height;
        let pixels = natural.0 * natural.1;
        let size = shown.width * shown.height * (pixels / full).min(1.0);
        let (loaded, bytes) = self.core.metrics.files.get(&id).copied().unwrap_or((0.0, usize::MAX));
        let poor = (bytes as f32) * 8.0 < LEAST_BITS * full.min(pixels);
        if covers || poor || !size.is_finite() || size <= self.candidate.as_ref().map_or(self.core.metrics.largest, |c| c.size) {
            return;
        }
        let url = url();
        let foreign = self.core.is_tainted(&url);
        self.candidate = Some(Largest { node: Some(n), size, image: Some((loaded, url, foreign)) });
    }

    fn text(&mut self, f: &Fragment, t: &TextFrag, at: &At) {
        if t.style.visibility != Visibility::Visible || t.style.font_size <= 0.0 || t.text.trim_ascii().is_empty() {
            return;
        }
        self.contentful = true;
        let Some((block, around)) = at.block else { return };
        let rect = Rect::new(at.view.x + f.rect.x, at.view.y + f.rect.y, f.rect.width, f.rect.height);
        if self.largest && dom::metrics(self.dom, block) & PAINTED == 0 && !t.style.glyph_color().is_transparent() {
            let shown = self.shown(at, rect);
            if !shown.is_empty() {
                self.texts.entry(block).and_modify(|r| *r = r.union(&shown)).or_insert(shown);
            }
        }
        if let Some(n) = t.node.filter(|_| self.shifts) {
            // A text that moves in its block moves the lines of the block (Layout Instability, section 2.3).
            let line = self.shown(at, Rect::new(around.x, rect.y, around.width, rect.height));
            if let Some(place) = self.places.get_mut(&n) {
                place.shown = place.shown.union(&line);
                if let Some((_, _, last)) = self.moved.last_mut().filter(|m| m.0 == n) {
                    last.shown = last.shown.union(&line);
                }
                return;
            }
            let start = if t.rtl { rect.width } else { 0.0 };
            let place = Place { corner: Point::new(at.layout.x + f.rect.x, at.layout.y + f.rect.y), layout: Point::new(at.layout.x + f.rect.x + start, at.layout.y + f.rect.y), view: Point::new(rect.x + start, rect.y), shown: line };
            if at.moved {
                self.places.insert(n, place);
            } else {
                self.place(n, place);
            }
        }
    }

    /// Records the place of a node. Returns true if the node moved.
    fn place(&mut self, n: NodeId, place: Place) -> bool {
        // Only the first fragment of a box has its start.
        if self.places.contains_key(&n) {
            return false;
        }
        self.places.insert(n, place);
        if dom::metrics(self.dom, n) & PLACED == 0 {
            return false;
        }
        let Some(before) = self.core.metrics.places.get(&n) else { return false };
        let far = |a: Point, b: Point| (a.x - b.x).abs() >= MOVED || (a.y - b.y).abs() >= MOVED;
        // A scroll moves a box in the viewport and not in the layout. A script can scroll to keep a box in its place.
        let moved = before.corner != place.corner && far(before.layout, place.layout) && far(before.view, place.view);
        if moved && !(before.shown.is_empty() && place.shown.is_empty()) {
            self.moved.push((n, *before, place));
        }
        moved
    }
}

/// True if the search can find another text or image for a box or a text with the style `new` than with the style
/// `old`: the facts of the style that `Search` reads. `measure_paint` asks this only after the first contentful paint and
/// without an observer of the layout shifts: then the decorations of a box (`decorated`) do not change a result. A new
/// style that needs a layout is not a question: the layout count changes.
pub(crate) fn reads_change(old: &ComputedStyle, new: &ComputedStyle) -> bool {
    let facts = |s: &ComputedStyle| (s.opacity <= 0.0, s.visibility, s.font_size <= 0.0, s.glyph_color().is_transparent(), s.object_fit);
    // A transform moves the boxes in the viewport (`Map::enter`).
    let moves = |s: &ComputedStyle| s.has_transform() || s.makes_space() || s.in_space;
    facts(old) != facts(new) || old.background_image != new.background_image || moves(old) || moves(new)
}

/// True if a box shows a background, a border, or a shadow.
fn decorated(b: &BoxFrag) -> bool {
    let style = &b.style;
    !style.background_color.resolve(style.color).is_transparent()
        || style.background_image.0.iter().any(|i| !matches!(i, BgImage::None))
        || !b.border.is_zero()
        || !style.box_shadow.is_empty()
}

/// The rectangle of an image in its content box.
fn fitted(fit: ObjectFit, content: Rect, width: f32, height: f32) -> Rect {
    if !(width > 0.0 && height > 0.0) {
        return Rect::default();
    }
    let contain = (content.width / width).min(content.height / height);
    let scale = match fit {
        ObjectFit::Fill => return content,
        ObjectFit::Contain => contain,
        ObjectFit::Cover => (content.width / width).max(content.height / height),
        ObjectFit::None => 1.0,
        ObjectFit::ScaleDown => contain.min(1.0),
    };
    // `object-position` does not count: the size is the same.
    let (w, h) = ((width * scale).min(content.width), (height * scale).min(content.height));
    Rect::new(content.x + (content.width - w) / 2.0, content.y + (content.height - h) / 2.0, w, h)
}

/// The layout shift value of a paint (Layout Instability, section 3), and its sources.
fn layout_shift(moved: Vec<(NodeId, Place, Place)>, view: &Rect) -> Option<(f32, Vec<Source>)> {
    let area = view.width * view.height;
    if moved.is_empty() || area <= 0.0 {
        return None;
    }
    let distance = moved.iter().map(|(_, a, b)| (a.view.x - b.view.x).abs().max((a.view.y - b.view.y).abs())).fold(0.0, f32::max);
    let rects: Vec<Rect> = moved.iter().flat_map(|(_, a, b)| [a.shown, b.shown]).filter(|r| !r.is_empty()).collect();
    let value = union_area(&rects) / area as f64 * f64::from((distance / view.width.max(view.height)).min(1.0));
    if value <= 0.0 {
        return None;
    }
    // The five sources with the largest areas. A source in another one tells nothing more.
    let contains = |a: &Rect, b: &Rect| b.is_empty() || (a.x <= b.x && a.y <= b.y && a.right() >= b.right() && a.bottom() >= b.bottom());
    let mut sources: Vec<(f32, Source)> = Vec::new();
    for (n, before, after) in moved {
        let (before, after) = (before.shown, after.shown);
        if sources.iter().any(|(_, s)| contains(&s.before, &before) && contains(&s.after, &after)) {
            continue;
        }
        let union = before.union(&after);
        let size = union.width * union.height;
        let at = sources.partition_point(|(s, _)| *s >= size);
        sources.insert(at, (size, Source { node: Some(n), before, after }));
        sources.truncate(5);
    }
    Some((value as f32, sources.into_iter().map(|s| s.1).collect()))
}

/// The area of the union of rectangles: a line that moves down over the edges, and a tree of the covered widths.
fn union_area(rects: &[Rect]) -> f64 {
    let mut xs: Vec<f32> = rects.iter().flat_map(|r| [r.x, r.right()]).collect();
    xs.sort_by(f32::total_cmp);
    xs.dedup();
    if xs.len() < 2 {
        return 0.0;
    }
    let mut edges: Vec<(f32, i32, usize, usize)> = Vec::with_capacity(rects.len() * 2);
    for r in rects {
        let at = |x: f32| xs.partition_point(|v| *v < x);
        edges.push((r.y, 1, at(r.x), at(r.right())));
        edges.push((r.bottom(), -1, at(r.x), at(r.right())));
    }
    edges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let leaves = (xs.len() - 1).next_power_of_two();
    let width = |from: usize, to: usize| f64::from(xs[to.min(xs.len() - 1)]) - f64::from(xs[from.min(xs.len() - 1)]);
    // For each node of the tree: the rectangles that cover all of it, and the width that is covered.
    let mut tree = vec![(0i32, 0.0f64); 2 * leaves];
    let (mut area, mut last) = (0.0, edges[0].0);
    for (y, add, from, to) in edges {
        area += tree[1].1 * (f64::from(y) - f64::from(last));
        last = y;
        let (mut l, mut r, mut span) = (from + leaves, to + leaves, 1);
        let (l0, r0) = (l, r);
        let update = |tree: &mut Vec<(i32, f64)>, i: usize, span: usize| {
            let first = i * span - leaves;
            tree[i].1 = if tree[i].0 > 0 {
                width(first, first + span)
            } else if span == 1 {
                0.0
            } else {
                tree[2 * i].1 + tree[2 * i + 1].1
            };
        };
        while l < r {
            if l & 1 == 1 {
                tree[l].0 += add;
                update(&mut tree, l, span);
                l += 1;
            }
            if r & 1 == 1 {
                r -= 1;
                tree[r].0 += add;
                update(&mut tree, r, span);
            }
            (l, r, span) = (l / 2, r / 2, span * 2);
        }
        for mut i in [l0, r0.max(1) - 1] {
            let mut span = 1;
            while i > 1 {
                (i, span) = (i / 2, span * 2);
                update(&mut tree, i, span);
            }
        }
    }
    area
}

/// The element that a script of the document sees as the target of an event: the host of a shadow tree.
fn visible_target(dom: &Dom, target: Option<NodeId>) -> Option<NodeId> {
    let mut node = target;
    while let Some(host) = node.and_then(|n| dom.containing_shadow_root(n)).and_then(|r| dom.shadow_host(r)) {
        node = Some(host);
    }
    node
}

/// The number of the type of an event in `EVENTS`.
pub(crate) fn event_index(kind: &str) -> Option<usize> {
    EVENTS.iter().position(|name| *name == kind)
}

/// Records an event of the user after its listeners. It started at `start`, and the listeners at `begin`.
pub(crate) fn note_event(vm: &mut Dom, event: usize, start: f64, begin: f64, cancelable: bool, target: Option<NodeId>) {
    let node = visible_target(vm, target);
    if let Some(c) = crate::js::core(vm) {
        let finish = c.now();
        c.metrics.event(event, start, begin, finish, cancelable, node);
    }
}

impl crate::page::Page {
    /// Records an event of the user that no listener gets.
    pub(crate) fn note_unheard(&mut self, target: NodeId, event: &crate::page::DomEvent) {
        if let Some(index) = event_index(&event.kind) {
            let (now, node) = (self.c.now(), visible_target(&self.dom, Some(target)));
            let cancelable = event.fields.iter().any(|f| matches!(f, ("cancelable", crate::page::EventField::Bool(true))));
            self.c.metrics.event(index, now, now, now, cancelable, node);
        }
    }

    /// Makes the entries of the last paint if the host took it.
    pub(crate) fn metrics_before(&mut self) {
        let taken = self.c.presented.taken.get().0;
        if self.c.presented.given != taken {
            self.c.presented.given = taken;
            self.each_frame(false, |page| page.c.give_frame(&mut page.dom));
        }
    }

    /// Examines the paint of this call of `pump`. The result is true if an observer waits for an entry, or for the time of the
    /// paint: the page then wants another call soon.
    pub(crate) fn metrics_after(&mut self, painted: bool) -> bool {
        if painted {
            self.c.presented.made += 1;
        }
        let number = self.c.presented.made;
        let wake = std::cell::Cell::new(false);
        self.each_frame(false, |page| {
            page.c.measure_paint(&page.dom, painted, number);
            let m = &page.c.metrics;
            wake.set(wake.get() || m.due() || (painted && m.watched != 0 && (m.frame.is_some() || !m.events.is_empty())));
        });
        wake.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_area_of_a_union_counts_each_point_one_time() {
        assert_eq!(union_area(&[]), 0.0);
        assert_eq!(union_area(&[Rect::new(0.0, 0.0, 10.0, 10.0)]), 100.0);
        assert_eq!(union_area(&[Rect::new(0.0, 0.0, 10.0, 10.0), Rect::new(5.0, 5.0, 10.0, 10.0), Rect::new(2.0, 2.0, 3.0, 3.0)]), 175.0);
        // Random rectangles on a grid, against a count of the cells.
        let mut seed = 7u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for _ in 0..200 {
            let rects: Vec<Rect> = (0..next(12) + 1).map(|_| Rect::new(next(20) as f32, next(20) as f32, next(9) as f32 + 1.0, next(9) as f32 + 1.0)).collect();
            let cells = (0..30).flat_map(|x| (0..30).map(move |y| (x as f32 + 0.5, y as f32 + 0.5))).filter(|(x, y)| rects.iter().any(|r| r.contains(*x, *y))).count();
            assert_eq!(union_area(&rects), cells as f64, "{rects:?}");
        }
    }
}
