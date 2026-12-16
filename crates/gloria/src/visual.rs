//! The visual viewport of the page: the part of the layout viewport that the screen shows, and its scale
//! (docs/browser-design.md, section 7, "The visual viewport").
//!
//! The host uses pixels of its screen. Everything else in the page uses pixels of the layout viewport. Each place and
//! each rectangle goes through `View` at the boundary to the host. Only the document of the page has a scale: the
//! visual viewport of a frame is its layout viewport.

use crate::geom::{Point, Rect, Size};
use crate::page::{Core, InputEvent, Page};

/// The scales that a page permits, if it does not state other ones. The numbers are the ones of Chrome on Android.
const MAX_SCALE: f32 = 5.0;

/// The visual viewport, for the host (`Page::visual_viewport`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualViewport {
    /// The pixels of the screen for one pixel of the page.
    pub scale: f32,
    /// The place of the visual viewport in the layout viewport, in pixels of the page.
    pub offset: Point,
    /// The size of the part that shows, in pixels of the page.
    pub size: Size,
    /// The smallest and the largest scale that the page permits. If they are equal, the user cannot zoom.
    pub min_scale: f32,
    pub max_scale: f32,
}

/// The scale of the page and the place of the visual viewport in the layout viewport.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pinch {
    pub scale: f32,
    pub offset: Point,
    pub min: f32,
    pub max: f32,
}

impl Default for Pinch {
    fn default() -> Pinch {
        Pinch { scale: 1.0, offset: Point::default(), min: 1.0, max: MAX_SCALE }
    }
}

/// The visual viewport of the current document: its scale, and its rectangle in the layout viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct View {
    pub scale: f32,
    pub rect: Rect,
}

impl View {
    pub fn offset(&self) -> Point {
        Point::new(self.rect.x, self.rect.y)
    }

    /// The matrix of the display list. `None`: the pixels of the page are the pixels of the screen.
    pub fn matrix(&self) -> Option<[f32; 6]> {
        let (s, at) = (self.scale, self.offset());
        (s != 1.0 || at != Point::default()).then(|| [s, 0.0, 0.0, s, 0.0 - at.x * s, 0.0 - at.y * s])
    }

    /// The place in the layout viewport of a point of the screen.
    pub fn point_in_page(&self, p: Point) -> Point {
        Point::new(p.x / self.scale + self.rect.x, p.y / self.scale + self.rect.y)
    }

    /// A rectangle of the layout viewport on the screen.
    pub fn rect_on_screen(&self, r: Rect) -> Rect {
        let s = self.scale;
        Rect::new((r.x - self.rect.x) * s, (r.y - self.rect.y) * s, r.width * s, r.height * s)
    }

    /// The number of pixels that a drawing needs for one pixel of the page: a power of two, so that a pinch does not
    /// make a new drawing for each step.
    pub fn detail(&self) -> f32 {
        match self.scale {
            s if s <= 1.0 => 1.0,
            s if s <= 2.0 => 2.0,
            _ => 4.0,
        }
    }

    fn event_in_page(&self, event: InputEvent) -> InputEvent {
        let at = |x, y| {
            let p = self.point_in_page(Point::new(x, y));
            (p.x, p.y)
        };
        match event {
            InputEvent::PointerMove { x, y } => {
                let (x, y) = at(x, y);
                InputEvent::PointerMove { x, y }
            }
            InputEvent::PointerDown { x, y, button } => {
                let (x, y) = at(x, y);
                InputEvent::PointerDown { x, y, button }
            }
            InputEvent::PointerUp { x, y, button } => {
                let (x, y) = at(x, y);
                InputEvent::PointerUp { x, y, button }
            }
            InputEvent::Wheel { x, y, dx, dy } => {
                let (x, y) = at(x, y);
                InputEvent::Wheel { x, y, dx: dx / self.scale, dy: dy / self.scale }
            }
            // A gesture has its distances in pixels of the screen: `Page::touch` does the change.
            other => other,
        }
    }
}

impl Core {
    /// The visual viewport of the current document.
    pub(crate) fn view(&self) -> View {
        if self.frame_id != 0 {
            return View { scale: 1.0, rect: Rect::new(0.0, 0.0, self.viewport.width, self.viewport.height) };
        }
        let p = &self.pinch;
        let shown = self.shown_size();
        View { scale: p.scale, rect: Rect::new(p.offset.x, p.offset.y, shown.width / p.scale, shown.height / p.scale) }
    }

    /// The size of the part of the screen that the keyboard does not cover.
    fn shown_size(&self) -> Size {
        Size::new(self.screen.width, (self.screen.height - self.keyboard).max(0.0))
    }

    /// The largest offset of the visual viewport in the layout viewport.
    pub(crate) fn view_room(&self) -> Point {
        let view = self.view().rect;
        // A division leaves a small rest: it is no room.
        let room = |layout: f32, shown: f32| if layout - shown > 0.01 { layout - shown } else { 0.0 };
        Point::new(room(self.viewport.width, view.width), room(self.viewport.height, view.height))
    }

    /// Sets the scale and the offset of the visual viewport. They go into their limits. The current document is the
    /// document of the page.
    pub(crate) fn set_view(&mut self, scale: f32, offset: Point) {
        debug_assert!(self.frame_id == 0);
        let old = self.view();
        self.pinch.scale = scale.clamp(self.pinch.min, self.pinch.max);
        let room = self.view_room();
        self.pinch.offset = Point::new(offset.x.clamp(0.0, room.x), offset.y.clamp(0.0, room.y));
        self.paint_dirty |= self.view() != old;
    }

    /// Moves the visual viewport in the layout viewport by a distance in pixels of the page. The result is the part
    /// of the distance that is left for the layout viewport.
    pub(crate) fn pan(&mut self, d: Point) -> Point {
        if self.frame_id != 0 || self.view_room() == Point::default() {
            return d;
        }
        let old = self.pinch.offset;
        self.set_view(self.pinch.scale, Point::new(old.x + d.x, old.y + d.y));
        let now = self.pinch.offset;
        Point::new(d.x - (now.x - old.x), d.y - (now.y - old.y))
    }

    /// The place of the visual viewport in the document.
    pub(crate) fn view_scroll(&self) -> Point {
        let at = self.view().offset();
        Point::new(self.scroll.x + at.x, self.scroll.y + at.y)
    }

    /// Changes the scale. The point of the screen stays above the same point of the page, if the limits permit it.
    pub(crate) fn zoom_at(&mut self, scale: f32, screen: Point) {
        let scale = scale.clamp(self.pinch.min, self.pinch.max);
        let at = self.view().point_in_page(screen);
        self.set_view(scale, Point::new(at.x - screen.x / scale, at.y - screen.y / scale));
    }
}

impl Page {
    /// The visual viewport: the part of the layout viewport that the screen shows. The scale changes with the pinch of
    /// two fingers (`InputEvent::Touch`) and with `set_page_scale`.
    pub fn visual_viewport(&self) -> VisualViewport {
        let (view, p) = (self.c.view(), &self.c.pinch);
        VisualViewport { scale: view.scale, offset: view.offset(), size: Size::new(view.rect.width, view.rect.height), min_scale: p.min, max_scale: p.max }
    }

    /// Sets the scale of the page, for a host that recognizes the gestures itself. The point (`x`, `y`) of the screen
    /// stays above the same point of the page. The page puts the scale into its limits (`VisualViewport`). The layout
    /// does not change: the display list has the scale as one transform around all items. `scroll_by` moves the
    /// visual viewport first.
    pub fn set_page_scale(&mut self, scale: f32, x: f32, y: f32) {
        if scale.is_finite() && x.is_finite() && y.is_finite() {
            self.c.zoom_at(scale, Point::new(x, y));
        }
    }

    /// Tells the page that the on-screen keyboard covers the lowest part of the screen: `height` is in pixels of the
    /// screen, and 0 means no keyboard. The visual viewport gets smaller, and the layout does not change, as in
    /// Chrome on Android. The control with the focus moves above the keyboard. A host that makes the viewport smaller
    /// with `set_viewport` does not call this function.
    pub fn set_keyboard_height(&mut self, height: f32) {
        let height = if height.is_finite() { height.clamp(0.0, self.c.screen.height) } else { 0.0 };
        if height == self.c.keyboard {
            return;
        }
        let opens = height > self.c.keyboard;
        self.c.keyboard = height;
        let p = self.c.pinch;
        self.c.set_view(p.scale, p.offset);
        self.c.paint_dirty = true;
        if opens {
            self.reveal_focus();
        }
    }

    /// An input event of the host in pixels of the page.
    pub(crate) fn event_in_page(&self, event: InputEvent) -> InputEvent {
        self.c.view().event_in_page(event)
    }

    /// Scrolls for the user by a distance in pixels of the page: the visual viewport moves first, and then the layout
    /// viewport of the current frame. `finger` is true while a finger scrolls or the pointer drags the thumb. Returns
    /// false if nothing moved.
    pub(crate) fn pan_viewport(&mut self, d: Point, finger: bool) -> bool {
        let before = self.c.view();
        let d = self.c.pan(d);
        let old = self.c.scroll;
        let to = self.viewport_scroll_range().clamp(Point::new(old.x + d.x, old.y + d.y));
        self.c.scroll_to(to.x, to.y);
        if self.c.scroll != old {
            let intent = if finger { crate::scroll::Intent::End } else { crate::scroll::Intent::Direction };
            self.c.user_scrolled(&self.dom, None, old, finger, intent);
        }
        self.c.scroll != old || self.c.view() != before
    }
}
