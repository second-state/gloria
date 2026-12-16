//! The visual viewport of the page: the part of the layout viewport that the screen shows, and its scale
//! (docs/browser-design.md, section 7, "The visual viewport").
//!
//! The host uses pixels of its screen. Everything else in the page uses pixels of the layout viewport. Each place and
//! each rectangle goes through `View` at the boundary to the host. Only the document of the page has a scale: the
//! visual viewport of a frame is its layout viewport.

pub(crate) mod tag;

use crate::dom::{Dom, NodeId};
use crate::geom::{Point, Rect, Size};
use crate::page::{Core, InputEvent, Page, Viewport};
use tag::{Tag, Widget, MAX_SCALE, WIDE};

/// The visual viewport, for the host (`Page::visual_viewport`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualViewport {
    /// The pixels of the screen for one pixel of the page.
    pub scale: f32,
    /// The place of the visual viewport in the layout viewport, in pixels of the page.
    pub offset: Point,
    /// The size of the part that shows, in pixels of the page.
    pub size: Size,
    /// The size of the layout viewport. It is the size of `Page::viewport`, if no `<meta name=viewport>` gives another
    /// one.
    pub layout_size: Size,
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
    /// The viewport tag of the document.
    tag: Option<Tag>,
    /// The scale that the tag gives, if the user does not zoom.
    initial: f32,
    /// The scale that the last double tap gave (`input::gesture`).
    pub zoomed: Option<f32>,
}

impl Default for Pinch {
    fn default() -> Pinch {
        Pinch { scale: 1.0, offset: Point::default(), min: 1.0, max: MAX_SCALE, tag: None, initial: 1.0, zoomed: None }
    }
}

/// The visual viewport of the current document: its scale, and its rectangle in the layout viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct View {
    pub scale: f32,
    pub rect: Rect,
}

/// A number of the host. A place or a distance that is not a number is 0: it would stay in the offsets of the page.
pub(crate) fn number(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-1e9, 1e9) } else { 0.0 }
}

impl Viewport {
    /// The viewport without sizes that are negative or that are no numbers.
    pub(crate) fn checked(self) -> Viewport {
        let ratio = self.device_pixel_ratio;
        Viewport { width: number(self.width).clamp(0.0, 1e7), height: number(self.height).clamp(0.0, 1e7), device_pixel_ratio: if ratio.is_finite() && ratio > 0.0 { ratio } else { 1.0 } }
    }
}

impl View {
    pub fn offset(&self) -> Point {
        Point::new(self.rect.x, self.rect.y)
    }

    /// The matrix of the display list. `None`: the pixels of the page are the pixels of the screen.
    pub fn matrix(&self) -> Option<[f32; 6]> {
        let (s, at) = (self.scale, self.offset());
        (s != 1.0 || at != Point::default()).then_some([s, 0.0, 0.0, s, 0.0 - at.x * s, 0.0 - at.y * s])
    }

    /// The place in the layout viewport of a point of the screen.
    pub fn point_in_page(&self, p: Point) -> Point {
        Point::new(number(p.x) / self.scale + self.rect.x, number(p.y) / self.scale + self.rect.y)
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
                InputEvent::Wheel { x, y, dx: number(dx) / self.scale, dy: number(dy) / self.scale }
            }
            // A gesture has its distances in pixels of the screen: `Page::touch` does the change.
            InputEvent::Touch { id, x, y, phase } => InputEvent::Touch { id, x: number(x), y: number(y), phase },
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
        let shown = self.shown_size(true);
        View { scale: p.scale, rect: Rect::new(p.offset.x, p.offset.y, shown.width / p.scale, shown.height / p.scale) }
    }

    /// The tag that has an effect. Only a device with a touch screen reads the viewport tag, as in Chrome.
    fn used_tag(&self) -> Tag {
        self.pinch.tag.filter(|_| self.touch_points > 0).unwrap_or_default()
    }

    /// The size of the part of the screen that the visual viewport has (`visual`), or that the layout viewport fills.
    fn shown_size(&self, visual: bool) -> Size {
        let covered = match self.used_tag().widget {
            Widget::ResizesContent => self.keyboard,
            Widget::ResizesVisual if visual => self.keyboard,
            _ => 0.0,
        };
        Size::new(self.screen.width, (self.screen.height - covered).max(0.0))
    }

    /// Calculates the layout viewport and the limits of the scale from the screen, the keyboard, and the viewport tag.
    /// The scale of the user stays, if `reset` is false. The current document is the document of the page. Returns
    /// true if the layout viewport changed.
    pub(crate) fn fit_viewport(&mut self, reset: bool) -> bool {
        let screen = self.shown_size(false);
        let fit = self.used_tag().fit(screen, if self.wide && self.touch_points > 0 { WIDE } else { screen.width });
        let reset = reset || self.pinch.scale == self.pinch.initial;
        // On the full screen, the screen shows the full element until the user zooms.
        let whole = self.fullscreen.on && self.pinch.scale == self.pinch.min;
        (self.pinch.min, self.pinch.max, self.pinch.initial) = (fit.min, fit.max, fit.initial);
        let new = Viewport { width: fit.layout.width, height: fit.layout.height, device_pixel_ratio: self.screen.device_pixel_ratio };
        let changed = new != self.viewport;
        if changed {
            self.viewport = new;
            // Media queries and viewport units read the viewport.
            self.style_dirty = true;
            self.reselect = true;
        }
        let scale = match () {
            _ if whole => fit.min,
            _ if reset => fit.initial,
            _ => self.pinch.scale,
        };
        self.set_view(scale, self.pinch.offset);
        changed
    }

    /// Reads the viewport tag of the document. If the last tag went away, the viewport stays, as in Chrome.
    pub(crate) fn read_viewport_tag(&mut self, dom: &Dom, nodes: &[NodeId]) {
        if self.frame_id != 0 {
            return;
        }
        let new = tag::find(dom, nodes);
        if new.is_none() || new == self.pinch.tag {
            return;
        }
        let old = std::mem::replace(&mut self.pinch.tag, new);
        // A new initial scale takes the zoom of the user away.
        let initial = |t: Option<Tag>| t.and_then(|t| t.initial);
        let reset = self.touch_points > 0 && initial(new).is_some() && initial(new) != initial(old);
        self.viewport_changed |= self.fit_viewport(reset);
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
        VisualViewport { scale: view.scale, offset: view.offset(), size: Size::new(view.rect.width, view.rect.height), layout_size: Size::new(self.c.viewport.width, self.c.viewport.height), min_scale: p.min, max_scale: p.max }
    }

    /// Sets the scale of the page, for a host that recognizes the gestures itself. The point (`x`, `y`) of the screen
    /// stays above the same point of the page. The page puts the scale into its limits (`VisualViewport`). The layout
    /// does not change: the display list has the scale as one transform around all items. `scroll_by` moves the
    /// visual viewport first. On a device without a touch screen (`set_touch_points`), the limits are 1 and 5.
    pub fn set_page_scale(&mut self, scale: f32, x: f32, y: f32) {
        if scale.is_finite() && x.is_finite() && y.is_finite() {
            self.c.zoom_at(scale, Point::new(x, y));
        }
    }

    /// Tells the page that the on-screen keyboard covers the lowest part of the screen: `height` is in pixels of the
    /// screen, and 0 means no keyboard. The visual viewport gets smaller, and the layout does not change, as in
    /// Chrome on Android. The property `interactive-widget` of the viewport tag can say something else. The control
    /// with the focus moves above the keyboard. A host that makes the viewport smaller
    /// with `set_viewport` does not call this function.
    pub fn set_keyboard_height(&mut self, height: f32) {
        let height = if height.is_finite() { height.clamp(0.0, self.c.screen.height) } else { 0.0 };
        if height == self.c.keyboard {
            return;
        }
        let opens = height > self.c.keyboard;
        self.c.keyboard = height;
        self.refit_viewport();
        self.c.paint_dirty = true;
        if opens {
            self.reveal_focus();
        }
    }

    /// A page without `<meta name=viewport>`, or with a tag that states no width and no scale, gets a layout viewport
    /// with a width of 980 pixels, and the screen shows it at the scale that fits, as in Chrome on Android. The
    /// default is false: such a page gets the size of `set_viewport`. The setting has an effect only on a device with
    /// a touch screen (`set_touch_points`).
    pub fn set_wide_fallback(&mut self, on: bool) {
        if self.c.wide != on {
            self.c.wide = on;
            self.refit_viewport();
        }
    }

    /// The screen, the keyboard, or the touch screen changed: the document gets its new layout viewport.
    pub(crate) fn refit_viewport(&mut self) {
        if self.c.fit_viewport(false) {
            self.viewport_resized();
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
