//! Touch input (`InputEvent::Touch`): the pointer events and the touch events of each finger, the tap, the
//! scroll of a drag, and the pinch of two fingers. The rules are in docs/browser-design.md, section 7, "Touch".
//!
//! A finger belongs to the document that it touched, also when it moves out of the frame. The state that has
//! nodes is in the data of that document (`dom::PointerState`), so it goes away with the document. The state
//! here has only numbers.

use super::pointer::{Border, Pointer};
use crate::dom::{DomTree, ElementState, NodeId};
use crate::geom::Point;
use crate::js;
use crate::page::{InputEvent, Page, PointerButton, TouchPhase};
use crate::style::{Display, Overflow, TouchAction};
use gloria_js::Value;

/// The largest distance in pixels between the start of a tap and its end. A larger move is a drag.
const SLOP: f32 = 10.0;

#[derive(Clone, Copy, Debug)]
pub(super) struct Finger {
    /// The number that the host gave.
    id: u32,
    /// `Touch.identifier`: the smallest number that no other finger has.
    slot: u32,
    pub(super) pointer: Pointer,
    /// The frame and the document that the finger touched (`Core::doc_id`).
    pub(super) frame: u32,
    pub(super) doc: u64,
    /// The place of the viewport of the frame in the viewport of the page at the start.
    origin: Point,
    /// The places in the viewport of the page.
    start: Point,
    at: Point,
    /// The places on the screen. The distances of the gestures are here: they do not depend on the scale.
    screen_start: Point,
    pub(super) screen: Point,
    /// The document gets the events of the finger. False after the start of a scroll, and for a finger on the
    /// open list of a `select`.
    live: bool,
    /// A listener canceled `pointerdown`: the tap has no mouse events.
    no_mouse: bool,
    /// A listener canceled `touchstart`: the finger does not tap and does not scroll.
    no_default: bool,
    /// The actions of `TouchAction` that the target and the elements around it permit, also around its frame.
    pub(super) permits: u8,
}

/// The axes on which a finger scrolls.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Axes {
    X,
    Y,
    /// The finger moves a page with a zoom.
    Both,
}

impl Axes {
    fn of(self, d: Point) -> Point {
        match self {
            Axes::X => Point::new(d.x, 0.0),
            Axes::Y => Point::new(0.0, d.y),
            Axes::Both => d,
        }
    }
}

/// What the fingers on the screen do.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Gesture {
    /// One finger that did not move: its end is a tap.
    Tap,
    /// One finger that moved. The page scrolls if no listener cancels the `touchmove` event.
    Undecided,
    /// The events belong to the page. No scroll and no tap follows.
    Page,
    /// The finger moves the thumb of a slider.
    Slider(u32),
    /// The finger scrolls.
    Scroll { finger: u32, axes: Axes, scroller: Scroller },
    /// The finger after a long press. A move extends the selection or starts a drag. No scroll and no tap follows.
    Held(u32),
    /// The finger drags an element (`drag`).
    Drag(u32),
    /// Two fingers that can zoom the page. The events belong to the page until the fingers move out of their slop.
    Pair([u32; 2]),
    /// Two fingers zoom the page.
    Pinch([u32; 2]),
}

/// What a finger scrolls: a thing of a document.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Scroller {
    frame: u32,
    doc: u64,
    kind: ScrollerKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ScrollerKind {
    /// The open list of a `select`, and a point in it.
    Popup(Point),
    /// A scroll container or a text control: `DocumentData::touch_scroller`.
    Element,
    Viewport,
}

/// A tap that the page gives to itself as the events of a pointer. The pointer events came before.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tap {
    pub pointer: Pointer,
    pub mouse: bool,
}

/// A finger that can be a long press.
#[derive(Clone, Copy)]
struct Press {
    at: f64,
    /// `pump` saw that the time is over. The host can have an `End` that it did not give to the page yet, so the long
    /// press starts in a later `pump`.
    due: bool,
}

pub(crate) struct TouchState {
    next_pointer: u32,
    fingers: Vec<Finger>,
    gesture: Gesture,
    pub tap: Option<Tap>,
    press: Option<Press>,
    /// A tap that waits for a second one (`gesture`).
    pub(super) waiting: Option<super::gesture::Waiting>,
}

impl TouchState {
    pub fn new() -> TouchState {
        // The mouse is the pointer 1.
        TouchState { next_pointer: 2, fingers: Vec::new(), gesture: Gesture::Tap, tap: None, press: None, waiting: None }
    }
}

fn minus(a: Point, b: Point) -> Point {
    Point::new(a.x - b.x, a.y - b.y)
}

/// The distance of two fingers and the point in the middle.
fn span(a: Point, b: Point) -> (f32, Point) {
    ((a.x - b.x).hypot(a.y - b.y), Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0))
}

impl Page {
    /// True while a finger scrolls the page or a scroll container. A host that gives a scroll its inertia reads
    /// this before it sends the `End` of the finger, and it sends `Wheel` events after the `End`: the page
    /// scrolls only as far as the finger moves.
    pub fn touch_scrolls(&self) -> bool {
        matches!(self.touch.gesture, Gesture::Scroll { .. })
    }

    /// True while fingers scroll or zoom the page.
    pub(crate) fn touch_moves_page(&self) -> bool {
        self.touch_scrolls() || matches!(self.touch.gesture, Gesture::Pinch(_))
    }

    /// True after a long press of the finger that is on the screen.
    pub(super) fn touch_holds(&self) -> bool {
        matches!(self.touch.gesture, Gesture::Held(_))
    }

    /// The time of the next step of the long press, while it can come.
    pub(super) fn long_press_at(&self) -> Option<f64> {
        self.touch.press.filter(|_| self.touch.gesture == Gesture::Tap && self.touch.fingers.len() == 1).map(|p| p.at)
    }

    /// The finger that does not move and that no listener took, if the time of its long press is over. The first call
    /// after the time only marks the press.
    pub(super) fn take_long_press(&mut self) -> Option<Finger> {
        let now = self.c.hosts.clock.now();
        let press = self.touch.press.filter(|p| p.at <= now)?;
        if !press.due {
            self.touch.press = Some(Press { at: now + super::gesture::LATE_END_TIME, due: true });
            return None;
        }
        self.touch.press = None;
        let [f] = self.touch.fingers[..] else { return None };
        (self.touch.gesture == Gesture::Tap && f.live && !f.no_default).then_some(f)
    }

    /// The element below the finger, if it is in the document that the finger touched, and the point in its viewport.
    pub(super) fn touched(&mut self, f: &Finger) -> Option<(NodeId, Point)> {
        let (frame, target, at) = self.touch_hit(f.start);
        let same = frame == f.frame && self.shown_document(frame).map(|d| d.0) == Some(f.doc);
        target.filter(|_| same).map(|n| (n, at))
    }

    pub(super) fn hold_finger(&mut self, f: &Finger) {
        self.touch.gesture = Gesture::Held(f.id);
    }

    /// Handles one finger at a point of the screen. The current frame is the frame of the page.
    pub(crate) fn touch(&mut self, id: u32, x: f32, y: f32, phase: TouchPhase) {
        let at = Point::new(x, y);
        let known = self.touch.fingers.iter().any(|f| f.id == id);
        match phase {
            TouchPhase::Start => {
                // The host did not send the end of the last touch with this number.
                if known {
                    self.touch_end(id, None);
                }
                self.touch_start(id, at);
            }
            _ if !known => {}
            TouchPhase::Move => self.touch_move(id, at),
            TouchPhase::End => self.touch_end(id, Some(at)),
            TouchPhase::Cancel => self.touch_end(id, None),
        }
    }

    fn finger(&mut self, id: u32) -> Option<&mut Finger> {
        self.touch.fingers.iter_mut().find(|f| f.id == id)
    }

    /// Runs a function in the document that a finger touched. `None`: the frame shows another document now.
    pub(super) fn in_document<T>(&mut self, frame: u32, doc: u64, f: impl FnOnce(&mut Page) -> T) -> Option<T> {
        if self.shown_document(frame).map(|d| d.0) != Some(doc) {
            return None;
        }
        self.in_frame(frame, |page| {
            page.dom.document_data_mut().held.clear();
            f(page)
        })
    }

    /// The innermost frame at a point of the viewport of the current frame, the element there, and the point in
    /// the viewport of that frame.
    fn touch_hit(&mut self, at: Point) -> (u32, Option<NodeId>, Point) {
        self.update_layout();
        if let Some((child, _, inner)) = self.frame_at(at.x, at.y) {
            if !crate::guard::stack_low() {
                if let Some(hit) = self.in_frame(child, |page| page.touch_hit(inner)) {
                    return hit;
                }
            }
        }
        (self.frame, self.element_at(at.x, at.y), at)
    }

    fn touch_start(&mut self, id: u32, screen: Point) {
        let first = self.touch.fingers.is_empty();
        self.second_touch(screen, first);
        let at = self.c.view().point_in_page(screen);
        if first {
            self.touch.gesture = Gesture::Tap;
        } else if matches!(self.touch.gesture, Gesture::Tap | Gesture::Undecided) {
            self.touch.gesture = Gesture::Page;
        }
        let (frame, target, local) = self.touch_hit(at);
        let Some((doc, _)) = self.shown_document(frame) else { return };
        let slot = (0..).find(|s| self.touch.fingers.iter().all(|f| f.slot != *s)).unwrap_or_default();
        let pointer = Pointer { id: self.touch.next_pointer, touch: true, primary: first };
        self.touch.next_pointer = self.touch.next_pointer.checked_add(1).unwrap_or(2);
        // The open list of a `select` gets the finger, not the document below it.
        let popup = self.in_frame(frame, |page| page.input.popup.is_some()).unwrap_or(false);
        let live = !popup && !self.touch_moves_page();
        let permits = if popup { 0 } else { target.map_or(TouchAction::AUTO.0, |n| self.permits(frame, n)) };
        let finger = Finger { id, slot, pointer, frame, doc, origin: minus(at, local), start: at, at, screen_start: screen, screen, live: live && target.is_some(), no_mouse: false, no_default: false, permits };
        self.touch.fingers.push(finger);
        self.touch.press = (first && finger.live).then(|| Press { at: self.c.hosts.clock.now() + super::gesture::LONG_PRESS_TIME, due: false });
        self.pair_fingers();
        let Some(target) = target.filter(|_| live) else { return };
        let result = self.in_document(frame, doc, |page| {
            page.hold(&[target]);
            page.move_over(Border::Pointer(pointer), Some(target), local, false);
            // The element under the finger captures the pointer before the first listener runs.
            let connected = page.dom.is_connected(target);
            let s = page.pointer_state(pointer);
            s.down = true;
            s.target = Some(target);
            s.pending = connected.then_some(target);
            if first {
                let old = page.dom.document_data().active;
                page.set_chain(old, ElementState::ACTIVE, false);
                let to = connected.then_some(target);
                page.set_chain(to, ElementState::ACTIVE, true);
                page.dom.document_data_mut().active = to;
            }
            let mouse = page.dispatch_event(target, pointer.event("pointerdown", local, PointerButton::Primary, true));
            (mouse, page.fire_touch("touchstart", &finger))
        });
        if let (Some((mouse, go)), Some(f)) = (result, self.finger(id)) {
            f.no_mouse = !mouse;
            f.no_default = !go;
        }
    }

    /// The second finger of two can start a pinch, also while the first one scrolls.
    fn pair_fingers(&mut self) {
        let [a, b] = self.touch.fingers[..] else {
            // A third finger ends the gesture of the two.
            if matches!(self.touch.gesture, Gesture::Pair(_)) {
                self.touch.gesture = Gesture::Page;
            }
            return;
        };
        let zooms = self.c.touch_points > 0 && self.c.pinch.min < self.c.pinch.max && a.permits & b.permits & TouchAction::PINCH != 0;
        if !zooms {
            return;
        }
        match self.touch.gesture {
            Gesture::Page => {
                // The slop of the pinch starts now.
                for f in &mut self.touch.fingers {
                    f.screen_start = f.screen;
                }
                self.touch.gesture = Gesture::Pair([a.id, b.id]);
            }
            Gesture::Scroll { .. } => self.touch.gesture = Gesture::Pinch([a.id, b.id]),
            _ => {}
        }
    }

    /// The places of two fingers on the screen: at the start, and now.
    fn pair(&self, ids: [u32; 2]) -> Option<[Finger; 2]> {
        let of = |id| self.touch.fingers.iter().find(|f| f.id == id).copied();
        Some([of(ids[0])?, of(ids[1])?])
    }

    /// The two fingers start the pinch if one of them moved out of its slop.
    fn decide_pinch(&mut self, ids: [u32; 2]) {
        let Some(pair) = self.pair(ids) else { return };
        // A listener canceled the `touchstart` of one of them.
        if pair.iter().any(|f| f.no_default) {
            self.touch.gesture = Gesture::Page;
            return;
        }
        let moved = |f: &Finger| (f.screen.x - f.screen_start.x).hypot(f.screen.y - f.screen_start.y) > SLOP;
        if !pair.iter().any(moved) {
            return;
        }
        self.touch.gesture = Gesture::Pinch(ids);
        // The page takes the fingers: the documents get no more events for them.
        for f in pair {
            if f.live {
                self.in_document(f.frame, f.doc, |page| page.cancel_finger(&f));
            }
            if let Some(f) = self.finger(f.id) {
                f.live = false;
            }
        }
    }

    /// One of the two fingers moved from a place on the screen: the page gets the new scale, and it follows the middle of
    /// the fingers.
    fn pinch(&mut self, ids: [u32; 2], id: u32, before: Point) {
        let Some([a, b]) = self.pair(ids) else { return };
        let (new, to) = span(a.screen, b.screen);
        let (old, from) = if id == a.id { span(before, b.screen) } else { span(a.screen, before) };
        self.update_layout();
        // Fingers that are very near have no direction.
        if old >= 1.0 && new >= 1.0 {
            let scale = self.c.pinch.scale * new / old;
            self.c.zoom_at(scale, from);
        }
        let scale = self.c.pinch.scale;
        self.pan_viewport(Point::new((from.x - to.x) / scale, (from.y - to.y) / scale), true);
    }

    fn touch_move(&mut self, id: u32, screen: Point) {
        let view = self.c.view();
        let Some(f) = self.finger(id) else { return };
        if f.screen == screen {
            return;
        }
        let at = view.point_in_page(screen);
        let before = std::mem::replace(&mut f.screen, screen);
        f.at = at;
        let finger = *f;
        match self.touch.gesture {
            Gesture::Scroll { finger, axes, scroller } => {
                if finger == id {
                    let d = minus(before, screen);
                    self.finger_scrolls(scroller, axes, Point::new(d.x / view.scale, d.y / view.scale));
                }
                return;
            }
            Gesture::Pinch(ids) => {
                if ids.contains(&id) {
                    self.pinch(ids, id, before);
                }
                return;
            }
            Gesture::Drag(of) => {
                if of == id {
                    self.drag_event(&InputEvent::PointerMove { x: at.x, y: at.y });
                }
                return;
            }
            _ => {}
        }
        let d = minus(finger.screen_start, screen);
        if self.touch.gesture == Gesture::Tap {
            if d.x.hypot(d.y) > SLOP {
                self.touch.gesture = Gesture::Undecided;
            } else if !finger.no_default {
                // A small move is a part of the tap: the document does not get it.
                return;
            }
        }
        let local = minus(at, finger.origin);
        let pointer = finger.pointer;
        let go = !finger.live
            || self
                .in_document(finger.frame, finger.doc, |page| {
                    page.update_layout();
                    let hit = page.element_at(local.x, local.y);
                    page.fire_pointer(pointer, "pointermove", hit, local, PointerButton::Primary, true);
                    page.fire_touch("touchmove", &finger)
                })
                .unwrap_or(false);
        match self.touch.gesture {
            Gesture::Slider(slider) if slider == id => {
                self.in_document(finger.frame, finger.doc, |page| {
                    if !page.part_pointer_move(local.x, local.y) {
                        page.slider_pointer_move(local.x);
                    }
                });
            }
            Gesture::Undecided if finger.no_default => self.touch.gesture = Gesture::Page,
            Gesture::Undecided if go => self.decide(finger, d),
            Gesture::Pair(ids) if go => self.decide_pinch(ids),
            Gesture::Held(of) if go && of == id => self.held_finger_moves(&finger, at, local),
            _ => {}
        }
    }

    /// A finger moves after its long press.
    fn held_finger_moves(&mut self, f: &Finger, at: Point, local: Point) {
        let drags = self.in_document(f.frame, f.doc, |page| {
            page.update_layout();
            if !page.start_drag(local) {
                page.drag_selection(local.x, local.y);
                page.document_drag(local.x, local.y);
                return false;
            }
            // The operation has the finger now.
            page.cancel_finger(f);
            true
        });
        if drags == Some(true) {
            self.touch.gesture = Gesture::Drag(f.id);
            if let Some(f) = self.finger(f.id) {
                f.live = false;
            }
            self.drag_step(at);
        }
    }

    /// Decides what a finger that moved out of its slop does. `d` is the distance from the place now to the
    /// start in pixels of the screen: the direction in which the page scrolls.
    fn decide(&mut self, f: Finger, d: Point) {
        self.touch.gesture = Gesture::Page;
        let local = minus(f.start, f.origin);
        let to = minus(f.at, f.origin);
        let horizontal = d.x.abs() > d.y.abs();
        let wanted = match (horizontal, d.x > 0.0, d.y > 0.0) {
            (true, true, _) => TouchAction::RIGHT,
            (true, false, _) => TouchAction::LEFT,
            (false, _, true) => TouchAction::DOWN,
            (false, _, false) => TouchAction::UP,
        };
        // The scroll has one axis: the axis of the larger distance. A page with a zoom moves on both.
        let (both, scale) = (d, self.c.view().scale);
        let mut axes = if horizontal { Axes::X } else { Axes::Y };
        let d = axes.of(d);
        if f.live {
            let allowed = self.in_document(f.frame, f.doc, |page| {
                page.update_layout();
                let target = page.pointer_state(f.pointer).target;
                if page.handle_pointer_down(local.x, local.y) {
                    page.touch.gesture = Gesture::Slider(f.id);
                    return false;
                }
                // The drag along a slider moves its thumb.
                if let Some(n) = target.filter(|n| horizontal && page.dom.is_connected(*n)) {
                    if page.slider_pointer_down(n, to.x) {
                        page.touch.gesture = Gesture::Slider(f.id);
                        return false;
                    }
                }
                target.is_some_and(|n| page.touch_allowed(n, wanted))
            });
            if allowed != Some(true) {
                return;
            }
        }
        // The innermost thing that can move in the direction. If nothing can move, the innermost thing that has
        // a range on the axis: the finger is at the end of the range.
        let (mut frame, mut place) = (f.frame, local);
        let mut found = None;
        loop {
            match self.in_frame(frame, |page| page.scroller_at(place, d)).flatten() {
                Some((scroller, true)) => {
                    found = Some(scroller);
                    break;
                }
                Some((scroller, false)) => found = found.or(Some(scroller)),
                None => {}
            }
            let Some((parent, element)) = self.c.frames.iter().find(|x| x.id == frame).map(|x| (x.parent, x.element)) else { break };
            let Some(content) = self.in_frame(parent, |page| page.box_of(element)).flatten().map(|b| b.content()) else { break };
            (frame, place) = (parent, Point::new(place.x + content.x, place.y + content.y));
        }
        let Some((scroller, node)) = found else { return };
        // The document holds the node while the listeners below run.
        self.in_document(scroller.frame, scroller.doc, |page| page.dom.document_data_mut().touch_scroller = node);
        if f.live {
            // The page takes the touch: the document gets no more events for it.
            self.in_document(f.frame, f.doc, |page| page.cancel_finger(&f));
            if let Some(f) = self.finger(f.id) {
                f.live = false;
            }
        }
        let pans = TouchAction::X | TouchAction::Y;
        if scroller.frame == 0 && scroller.kind == ScrollerKind::Viewport && self.c.view_room() != Point::default() && f.permits & pans == pans {
            axes = Axes::Both;
        }
        self.touch.gesture = Gesture::Scroll { finger: f.id, axes, scroller };
        // The slop does not scroll.
        let d = axes.of(both);
        let long = d.x.hypot(d.y);
        let rest = |v: f32| v.signum() * (v.abs() - SLOP * v.abs() / long).max(0.0) / scale;
        self.finger_scrolls(scroller, axes, Point::new(rest(d.x), rest(d.y)));
    }

    /// `touch-action` of one element. `None`: the property does not apply to the inline box of text.
    fn touch_action(&self, n: NodeId) -> Option<u8> {
        let s = self.dom.style(n)?;
        let applies = s.display != Display::Inline || self.dom.element(n).is_some_and(|e| matches!(&*e.name.local, "img" | "svg" | "canvas" | "iframe" | "video" | "input" | "button" | "select" | "textarea"));
        applies.then_some(s.touch_action.0)
    }

    /// True if `touch-action` of an element and of the elements around it, up to the nearest scroll container,
    /// permits a scroll in the direction (Pointer Events, section 9.3).
    fn touch_allowed(&self, n: NodeId, direction: u8) -> bool {
        let dom = &self.dom;
        let mut cur = Some(n);
        while let Some(n) = cur {
            if self.touch_action(n).is_some_and(|bits| bits & direction == 0) {
                return false;
            }
            if dom.style(n).is_some_and(|s| s.scrolls()) {
                return true;
            }
            cur = dom.flat_parent_element(n);
        }
        true
    }

    /// The actions that `touch-action` of an element and of all elements around it permits. The elements around the
    /// `iframe` element of its document count too: a pinch zooms the page, not the frame.
    fn permits(&mut self, frame: u32, target: NodeId) -> u8 {
        let (mut frame, mut cur) = (frame, target);
        let mut out = TouchAction::AUTO.0;
        loop {
            let bits = self.in_frame(frame, |page| {
                let chain = std::iter::successors(Some(cur), |n| page.dom.flat_parent_element(*n));
                chain.filter_map(|n| page.touch_action(n)).fold(TouchAction::AUTO.0, |a, b| a & b)
            });
            out &= bits.unwrap_or(0);
            match self.c.frames.iter().find(|f| f.id == frame) {
                Some(f) => (frame, cur) = (f.parent, f.element),
                None => return out,
            }
        }
    }

    /// The thing at a point of the current frame that a scroll by `d` moves, with its node, and true if it can
    /// move. `None`: nothing at the point has a range on the axis.
    fn scroller_at(&mut self, at: Point, d: Point) -> Option<((Scroller, Option<NodeId>), bool)> {
        let of = |page: &Page, kind, node| (Scroller { frame: page.frame, doc: page.c.doc_id, kind }, node);
        if self.input.popup.is_some() {
            return Some((of(self, ScrollerKind::Popup(at), None), true));
        }
        let mut end = None;
        let axis = |range: &crate::paint::build::ScrollRange| if d.x != 0.0 { range.size().x > 0.0 } else { range.size().y > 0.0 };
        for (n, range) in self.scroll_boxes(at.x, at.y) {
            let old = self.dom.scroll_offset(n);
            let found = of(self, ScrollerKind::Element, Some(n));
            if range.clamp(Point::new(old.x + d.x, old.y + d.y)) != old {
                return Some((found, true));
            }
            if axis(&range) {
                end = end.or(Some(found));
            }
            let (stop_x, stop_y) = self.overscroll_stops(Some(n));
            if if d.x != 0.0 { stop_x } else { stop_y } {
                return Some((end.unwrap_or(found), false));
            }
        }
        let range = self.viewport_scroll_range();
        let old = self.c.scroll;
        let view = of(self, ScrollerKind::Viewport, None);
        let room = self.c.view_room();
        let at = self.c.view().offset();
        let pans = |d: f32, at: f32, room: f32| (d < 0.0 && at > 0.0) || (d > 0.0 && at < room);
        let pans = pans(d.x, at.x, room.x) || pans(d.y, at.y, room.y);
        if pans || range.clamp(Point::new(old.x + d.x, old.y + d.y)) != old {
            return Some((view, true));
        }
        if if d.x != 0.0 { room.x > 0.0 } else { room.y > 0.0 } {
            return Some((view, false));
        }
        end.or(axis(&range).then_some(view)).map(|found| (found, false))
    }

    /// The distance is in pixels of the page.
    fn finger_scrolls(&mut self, scroller: Scroller, axes: Axes, d: Point) {
        let Point { x: dx, y: dy } = axes.of(d);
        self.in_document(scroller.frame, scroller.doc, |page| {
            page.update_layout();
            let node = page.dom.document_data().touch_scroller.filter(|n| page.dom.is_connected(*n));
            match (scroller.kind, node) {
                (ScrollerKind::Popup(at), _) => {
                    page.popup_wheel(at.x, at.y, dy);
                }
                (ScrollerKind::Viewport, _) => {
                    page.pan_viewport(Point::new(dx, dy), true);
                }
                (ScrollerKind::Element, Some(n)) => {
                    let range = page.user_range(n, page.c.scroll_area(n));
                    page.scroll_box(n, range, dx, dy, true);
                }
                _ => {}
            }
        });
    }

    /// Dispatches the events of a finger that the page or the system took. The current frame has its document.
    fn cancel_finger(&mut self, f: &Finger) {
        let at = minus(f.at, f.origin);
        let target = self.pointer_state(f.pointer).target.filter(|n| self.dom.is_connected(*n));
        self.fire_pointer(f.pointer, "pointercancel", target, at, PointerButton::Primary, false);
        self.pointer_cancel_default();
        self.finger_leaves(f, at);
        self.fire_touch("touchcancel", f);
        self.dom.document_data_mut().pointers.retain(|p| p.id != f.pointer.id);
    }

    fn finger_leaves(&mut self, f: &Finger, at: Point) {
        self.release_pointer(f.pointer, at);
        self.move_over(Border::Pointer(f.pointer), None, at, false);
    }

    /// The end of a finger. `at` is `None` if the system took the touch.
    fn touch_end(&mut self, id: u32, at: Option<Point>) {
        if let Some(at) = at {
            self.touch_move(id, at);
        }
        let Some(i) = self.touch.fingers.iter().position(|f| f.id == id) else { return };
        let f = self.touch.fingers.remove(i);
        let mut tap = self.touch.gesture == Gesture::Tap && at.is_some() && self.shown_document(f.frame).map(|d| d.0) == Some(f.doc);
        if at.is_some() && f.live {
            self.activate_frames(f.frame);
        }
        let slider = self.touch.gesture == Gesture::Slider(id);
        let go = self.in_document(f.frame, f.doc, |page| {
            let mut go = true;
            if f.live && at.is_none() {
                page.cancel_finger(&f);
            } else if f.live {
                page.update_layout();
                let local = minus(f.at, f.origin);
                let hit = page.element_at(local.x, local.y);
                page.fire_pointer(f.pointer, "pointerup", hit, local, PointerButton::Primary, false);
                page.finger_leaves(&f, local);
                let pressed = page.dom.document_data_mut().active.take();
                page.set_chain(pressed, ElementState::ACTIVE, false);
                go = page.fire_touch("touchend", &f);
                page.dom.document_data_mut().pointers.retain(|p| p.id != f.pointer.id);
            }
            if slider {
                page.input.part = None;
                page.slider_release();
            }
            go
        });
        match self.touch.gesture {
            // The other finger moves the page.
            Gesture::Pinch(ids) if ids.contains(&id) => {
                let pans = TouchAction::X | TouchAction::Y;
                let scroller = Scroller { frame: 0, doc: self.c.doc_id, kind: ScrollerKind::Viewport };
                self.touch.gesture = match self.touch.fingers.iter().find(|o| ids.contains(&o.id)) {
                    Some(o) if o.permits & pans == pans => Gesture::Scroll { finger: o.id, axes: Axes::Both, scroller },
                    _ => Gesture::Page,
                };
                return;
            }
            Gesture::Pair(ids) if ids.contains(&id) => self.touch.gesture = Gesture::Page,
            Gesture::Held(of) if of == id => {
                self.touch.gesture = Gesture::Page;
                self.in_document(f.frame, f.doc, |page| (page.input.press, page.input.drag, page.input.doc_drag) = (None, None, None));
            }
            Gesture::Drag(of) if of == id => {
                self.touch.gesture = Gesture::Page;
                let (x, y) = (f.at.x, f.at.y);
                let button = PointerButton::Primary;
                self.drag_event(&if at.is_some() { InputEvent::PointerUp { x, y, button } } else { InputEvent::PointerCancel });
            }
            _ => {}
        }
        if self.touch_scrolls() || slider {
            // The other fingers do nothing until they leave the screen.
            let scrolls = matches!(self.touch.gesture, Gesture::Scroll { finger, .. } if finger == id);
            if scrolls || slider {
                self.touch.gesture = Gesture::Page;
            }
        }
        tap &= go == Some(true) && !f.no_default;
        if tap {
            self.tap_ends(f);
        } else if self.touch.fingers.is_empty() {
            // The finger after the first tap was no tap.
            self.give_waiting_tap();
        }
    }

    /// The finger is an action of the user in its document and in each document around it.
    fn activate_frames(&mut self, frame: u32) {
        self.c.picker_spent = false;
        self.downloads = 0;
        self.print_spent = false;
        let now = self.c.hosts.clock.now();
        let mut cur = Some(frame);
        while let Some(id) = cur {
            self.in_frame(id, |page| page.c.activated = now);
            cur = self.c.frames.iter().find(|f| f.id == id).map(|f| f.parent);
        }
    }

    /// The default action of a tap: the mouse events and the `click` at the place of the tap. A touch listener
    /// can change the tree, so the page looks for the element again. The events go only to the document that the
    /// finger touched: a page that moves a frame of another origin below the finger gives that frame no click, and
    /// no action of the user.
    pub(super) fn tap(&mut self, f: &Finger) {
        self.touch.tap = Some(Tap { pointer: f.pointer, mouse: !f.no_mouse });
        let Point { x, y } = f.start;
        let button = PointerButton::Primary;
        for event in [InputEvent::PointerMove { x, y }, InputEvent::PointerDown { x, y, button }, InputEvent::PointerUp { x, y, button }] {
            // A listener of the event before this one can change the tree too.
            let frame = self.touch_hit(f.start).0;
            if frame != f.frame || self.shown_document(frame).map(|d| d.0) != Some(f.doc) {
                // The press of the tap ends without a click.
                self.in_document(f.frame, f.doc, |page| page.pointer_cancel_default());
                break;
            }
            self.route_event(event);
        }
        self.touch.tap = None;
    }

    /// Dispatches a touch event at the element that the finger touched. Returns true if no listener canceled
    /// it. The current frame has the document of the finger. The lists have only the fingers of this document.
    fn fire_touch(&mut self, kind: &'static str, f: &Finger) -> bool {
        let ended = matches!(kind, "touchend" | "touchcancel");
        let mut fingers: Vec<Finger> = self.touch.fingers.iter().filter(|o| o.live && o.frame == f.frame && o.doc == f.doc && !(ended && o.id == f.id)).copied().collect();
        if ended {
            fingers.push(*f);
        }
        let count = fingers.len() - usize::from(ended);
        let pointers = &self.dom.document_data().pointers;
        let target_of = |f: &Finger| pointers.iter().find(|p| p.id == f.pointer.id).and_then(|p| p.target);
        let fingers: Vec<(u32, u32, NodeId, Point)> = fingers.iter().filter_map(|f| Some((f.id, f.slot, target_of(f)?, minus(f.at, f.origin)))).collect();
        let Some(changed) = fingers.iter().position(|o| o.0 == f.id) else { return true };
        let target = fingers[changed].2;
        let scroll = self.c.scroll;
        self.task(move |vm| {
            let number = |v: f32| Value::num(v as f64);
            let values = fingers.iter().flat_map(|(_, slot, n, at)| [Value::num(*slot as f64), n.value(), number(at.x), number(at.y)]).collect();
            let list = Value::obj(vm.new_array(values));
            let kind = vm.str(kind);
            let args = [kind, list, Value::num(count as f64), Value::num(changed as f64), number(scroll.x), number(scroll.y)];
            // A document without the interfaces of touch gets no touch events (`Page::set_touch_points`).
            match js::optional_hook(vm, "makeTouchEvent", &args)? {
                Some(event) => js::events::fire_made(vm, target.value(), event, true),
                None => Ok(true),
            }
        })
        .unwrap_or(true)
    }
}

impl Page {
    /// The part of the range of a scroll container that the user can scroll: `overflow: hidden` and
    /// `overflow: clip` let only a script scroll. The text of an `input` moves with each value of `overflow`.
    pub(crate) fn user_range(&self, n: NodeId, range: crate::paint::build::ScrollRange) -> crate::paint::build::ScrollRange {
        match self.dom.style(n) {
            Some(s) if !self.dom.is_html(n, "input") => limit(range, self.dom.scroll_offset(n), s.overflow_x, s.overflow_y),
            _ => range,
        }
    }

    /// The same for the viewport: it has `overflow` of the root element, or of the body if the root element has
    /// `visible` (CSS Overflow 3, section 3.3).
    pub(crate) fn viewport_scroll_range(&self) -> crate::paint::build::ScrollRange {
        let dom = &self.dom;
        let Some(root) = dom.root_element() else { return self.c.scroll_range };
        let body = dom.children(root).find(|c| dom.is_html(*c, "body"));
        let style = dom.style(root).filter(|s| s.clips_overflow()).or_else(|| body.and_then(|b| dom.style(b)));
        match style {
            Some(s) => limit(self.c.scroll_range, self.c.scroll, s.overflow_x, s.overflow_y),
            None => self.c.scroll_range,
        }
    }
}

/// On an axis that the user cannot scroll, the range is the offset that the script selected.
fn limit(mut range: crate::paint::build::ScrollRange, now: Point, x: Overflow, y: Overflow) -> crate::paint::build::ScrollRange {
    let fixed = |o: Overflow| matches!(o, Overflow::Hidden | Overflow::Clip);
    if fixed(x) {
        (range.min.x, range.max.x) = (now.x, now.x);
    }
    if fixed(y) {
        (range.min.y, range.max.y) = (now.y, now.y);
    }
    range
}
