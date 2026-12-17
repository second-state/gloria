//! The gestures of a finger that need the clock (docs/browser-design.md, section 7, "Touch"). The double tap: a tap
//! waits for a second one, and the two zoom the page to the block at the point. The long press: the rest of it is in
//! `menu`.

use super::menu::AfterPress;
use super::touch::Finger;
use crate::dom::DomTree;
use crate::geom::{Point, Rect};
use crate::page::Page;
use crate::style::TouchAction;

/// The longest time in milliseconds between the end of a tap and the start of the second one.
pub(super) const DOUBLE_TAP_TIME: f64 = 300.0;

/// The time in milliseconds after which a finger that does not move is a long press.
pub(super) const LONG_PRESS_TIME: f64 = 500.0;

/// The time in milliseconds that a host has after `LONG_PRESS_TIME` to give the page an `End` that is late: one frame.
pub(super) const LATE_END_TIME: f64 = 16.0;

/// The largest distance in pixels of the screen between the two taps.
const DOUBLE_TAP_DISTANCE: f32 = 100.0;

/// The margin in pixels of the screen at each side of the block, and the smallest one at the edge of the page.
const MARGIN: f32 = 5.0;
const MIN_MARGIN: f32 = 2.0;

/// The space in pixels of the page below the point in a block that is higher than the screen.
const TOUCH_PADDING: f32 = 14.0;

/// The text has its full size at this scale: a double tap gives no larger one.
const LEGIBLE: f32 = 1.0;

/// A double tap makes the page larger at least by this factor of the smallest scale.
const ALREADY_LEGIBLE: f32 = 1.2;

/// A tap that waits for a second tap.
#[derive(Clone, Copy)]
pub(super) struct Waiting {
    finger: Finger,
    until: f64,
    /// The finger of the second tap is on the screen.
    second: bool,
}

impl Page {
    /// True if a double tap on the element of the finger zooms the page. A page whose layout viewport has the width of
    /// the screen has no such zoom, as in Chrome.
    fn double_tap_zooms(&self, f: &Finger) -> bool {
        self.c.pinch.min < self.c.pinch.max && self.c.viewport.width > self.c.screen.width && f.permits & TouchAction::DOUBLE_TAP != 0
    }

    fn completes(&self, w: &Waiting, at: Point) -> bool {
        let start = w.finger.screen;
        (at.x - start.x).hypot(at.y - start.y) <= DOUBLE_TAP_DISTANCE
    }

    /// A finger touches the screen while a tap waits.
    pub(super) fn second_touch(&mut self, at: Point, first: bool) {
        let Some(w) = self.touch.waiting else { return };
        if first && self.c.hosts.clock.now() <= w.until && self.completes(&w, at) {
            self.touch.waiting = Some(Waiting { second: true, ..w });
        } else {
            self.give_waiting_tap();
        }
    }

    /// The end of a tap.
    pub(super) fn tap_ends(&mut self, f: Finger) {
        if let Some(w) = self.touch.waiting.take_if(|w| w.second) {
            if self.double_tap_zooms(&f) {
                self.double_tap(&f);
                return;
            }
            self.tap(&w.finger);
        }
        if self.double_tap_zooms(&f) {
            let until = self.c.hosts.clock.now() + DOUBLE_TAP_TIME;
            self.touch.waiting = Some(Waiting { finger: f, until, second: false });
        } else {
            self.tap(&f);
        }
    }

    /// The tap that waits gets its events: no second one came.
    pub(super) fn give_waiting_tap(&mut self) {
        if let Some(w) = self.touch.waiting.take() {
            self.tap(&w.finger);
        }
    }

    /// The time at which the tap that waits gets its events.
    pub(super) fn waiting_until(&self) -> Option<f64> {
        self.touch.waiting.filter(|w| !w.second).map(|w| w.until)
    }

    /// Zooms the page to the block at the point, or back to the smallest scale. The rules and the numbers are the ones of
    /// `WebViewImpl::AnimateDoubleTapZoom` of Chrome, without the animation.
    fn double_tap(&mut self, f: &Finger) {
        self.update_layout();
        let screen = self.c.view();
        let at = screen.point_in_page(f.screen);
        let (scale, min) = (screen.scale, self.c.pinch.min);
        let to = self.block_rect(at).map(|block| self.fit_block(block, at)).filter(|(new, _)| {
            // The second double tap at a block goes back.
            (new - scale).abs() >= 0.01 && !(self.c.pinch.zoomed == Some(scale) && scale != min)
        });
        let Some((new, origin)) = to else {
            self.c.pinch.zoomed = None;
            self.c.zoom_at(min, f.screen);
            return;
        };
        self.c.zoom_at(new, f.screen);
        let now = self.c.view();
        self.c.pinch.zoomed = Some(now.scale);
        self.pan_viewport(Point::new(origin.x - now.rect.x, origin.y - now.rect.y), false);
    }

    /// The rectangle of the block at a point in the layout viewport. A frame is one block.
    fn block_rect(&self, at: Point) -> Option<Rect> {
        let mut cur = self.element_at(at.x, at.y);
        while let Some(n) = cur {
            if crate::editing::is_block(&self.dom, n) || self.dom.is_html(n, "iframe") {
                return self.box_of(n).map(|b| b.rect).filter(|r| r.width > 0.0 && r.height > 0.0);
            }
            cur = self.dom.flat_parent_element(n);
        }
        None
    }

    /// The scale that shows a block, and the place of the visual viewport in the layout viewport before a scroll.
    fn fit_block(&self, block: Rect, at: Point) -> (f32, Point) {
        let view = self.c.view();
        let (width, height) = (view.rect.width * view.scale, view.rect.height * view.scale);
        // The margins are a part of the block: they have their size at the scale that shows all of the block.
        let part = block.width / width;
        let (wanted, least) = (MARGIN * part, MIN_MARGIN * part);
        let range = self.c.scroll_range;
        let page_left = range.min.x - self.c.scroll.x;
        let page_right = range.max.x - self.c.scroll.x + self.c.viewport.width;
        let (mut left, mut right) = (wanted, wanted);
        if left > block.x - page_left {
            left = (block.x - page_left).max(0.0);
            right = left.max(least);
        }
        let room = (page_right - block.x - block.width).max(0.0);
        if right > room {
            right = room;
            left = left.min(right.max(least));
        }
        let mut r = Rect::new(block.x - left, block.y, block.width + left + right, block.height);
        let legible = self.c.pinch.min * ALREADY_LEGIBLE;
        let mut scale = (width / r.width).min(LEGIBLE);
        if view.scale < legible {
            scale = scale.max(legible);
        }
        let scale = scale.clamp(self.c.pinch.min, self.c.pinch.max);
        let (shown_w, shown_h) = (width / scale, height / scale);
        // A low block is in the middle of the screen. In a high one, the point stays on the screen.
        if r.height < shown_h {
            r.y -= (shown_h - r.height) / 2.0;
        } else {
            r.y = r.y.max(at.y + TOUCH_PADDING - shown_h);
        }
        if r.width < shown_w {
            r.x -= (shown_w - r.width) / 2.0;
        } else {
            r.x = r.x.max(at.x + TOUCH_PADDING - shown_w);
        }
        (scale, Point::new(r.x, r.y))
    }

    /// The long press of a finger: the `contextmenu` event, then the menu of the host and the selection of a word. The
    /// release gives no click.
    fn long_press(&mut self, f: Finger) {
        // The tap before the long press was no part of a double tap.
        self.give_waiting_tap();
        let Some((target, at)) = self.touched(&f) else { return };
        // A finger that rests on a slider or on the bar of a media element moves its thumb later.
        if self.in_document(f.frame, f.doc, |page| page.is_slider(target) || super::media::has_bar(&page.dom, target)) != Some(false) {
            return;
        }
        self.hold_finger(&f);
        let after = self.in_document(f.frame, f.doc, |page| page.long_press_menu(target, at, f.pointer));
        let Some(AfterPress::Select(target)) = after else { return };
        // The commands of the host go to the document with the focus: each document around it gives the focus to its frame.
        let mut around = Vec::new();
        let mut id = f.frame;
        while let Some(frame) = self.c.frames.iter().find(|x| x.id == id) {
            let (parent, element) = (frame.parent, frame.element);
            let Some((doc, _)) = self.shown_document(parent) else { return };
            around.push((parent, doc, element));
            id = parent;
        }
        for (parent, doc, element) in around.into_iter().rev() {
            self.in_document(parent, doc, |page| {
                if page.dom.is_connected(element) {
                    page.focus_by_press(Some(element), false);
                }
            });
        }
        // The listeners of the focus can move the frame.
        if self.touched(&f) == Some((target, at)) {
            self.in_document(f.frame, f.doc, |page| page.long_press_select(target, at));
        }
    }

    /// The work of `pump` for the fingers: the time of a long press, and the time of a tap that waits.
    pub(crate) fn touch_tick(&mut self) {
        let long = self.take_long_press();
        let tap = self.waiting_until().is_some_and(|t| t <= self.c.hosts.clock.now());
        if long.is_none() && !tap {
            return;
        }
        self.busy += 1;
        if tap {
            self.give_waiting_tap();
        }
        if let Some(f) = long {
            self.long_press(f);
        }
        self.busy -= 1;
        self.run_later();
    }

    /// The time of the next call of `touch_tick` that has work.
    pub(crate) fn touch_next(&self) -> Option<f64> {
        [self.waiting_until(), self.long_press_at()].into_iter().flatten().reduce(f64::min)
    }
}
