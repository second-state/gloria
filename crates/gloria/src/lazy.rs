//! `loading="lazy"` of `img` and `iframe` elements (HTML Standard, "lazy loading attributes").
//!
//! An element in the lazy state does not load its source until its box is within `MARGIN` of the viewport and of
//! each box around it that clips its content. `Core::collect` lists the `img` elements of the document that wait, and
//! `Page::sync_frames` lists the `iframe` elements that wait. After the update of a frame of `Page::pump`,
//! `Page::lazy_loads` compares their boxes with the viewport if the layout or a scroll offset changed since the last
//! check. The check reads the boxes of the last layout: a scroll makes no layout.

use crate::dom::{Dom, DomTree, NodeId};
use crate::geom::{Point, Rect};
use crate::page::{Core, Page};

/// The distance from the viewport at which a lazy element loads: the value of Chrome for a fast connection
/// (`lazyImageLoadingDistanceThresholdPx4G`). The margin applies on the four sides, also to a scroll container.
pub(crate) const MARGIN: f32 = 1250.0;

/// The lazy elements of a document that wait for their load.
#[derive(Default)]
pub(crate) struct Waiting {
    /// The `img` elements of the document. `Core::collect` writes the list, so it has only connected elements.
    pub(crate) images: Vec<NodeId>,
    /// The `iframe` elements of the document. `Page::sync_frames` writes the list.
    pub(crate) frames: Vec<NodeId>,
    /// The layout of the last check (`Core::layout_count`).
    seen: Option<u64>,
    /// A list or a scroll offset changed after the last check.
    pub(crate) stale: bool,
}

impl Waiting {
    /// True if a check can find an element that came near the viewport.
    fn due(&mut self, layout: u64) -> bool {
        if self.images.is_empty() && self.frames.is_empty() {
            return false;
        }
        let due = self.stale || self.seen != Some(layout);
        self.stale = false;
        self.seen = Some(layout);
        due
    }
}

/// True if the `loading` attribute of an element is in the lazy state. An invalid value is the eager state.
pub(crate) fn is_lazy(dom: &Dom, n: NodeId) -> bool {
    dom.attr(n, "loading").is_some_and(|v| v.eq_ignore_ascii_case("lazy"))
}

/// True if the box of an element is within `MARGIN` of the viewport and of each box around it that clips its
/// content. An element without a box is never near. The test does not apply the transforms.
pub(crate) fn near(dom: &Dom, n: NodeId, scroll: Point, viewport: (f32, f32)) -> bool {
    let Some(rect) = dom.layout_rect(n) else { return false };
    let touches = |r: &Rect, area: &Rect| r.x <= area.right() + MARGIN && r.right() >= area.x - MARGIN && r.y <= area.bottom() + MARGIN && r.bottom() >= area.y - MARGIN;
    // The rectangle of the element moves with the scroll offset of each scroll container around it.
    let mut offset = Point::default();
    let mut at = n;
    loop {
        let (block, fixed) = crate::scroll::containing_block(dom, at);
        let Some(p) = block else {
            let scroll = if fixed { Point::default() } else { scroll };
            let shown = rect.translate(-offset.x - scroll.x, -offset.y - scroll.y);
            return touches(&shown, &Rect::new(0.0, 0.0, viewport.0, viewport.1));
        };
        let s = dom.scroll_offset(p);
        offset = Point::new(offset.x + s.x, offset.y + s.y);
        if let Some(area) = dom.layout_rect(p).filter(|_| dom.style(p).is_some_and(|s| s.clips_overflow())) {
            // The box of the container has the scroll offsets of the containers around it too.
            let outer = Point::new(offset.x - s.x, offset.y - s.y);
            let inner = area.translate(-outer.x, -outer.y);
            if !touches(&rect.translate(-offset.x, -offset.y), &inner) {
                return false;
            }
        }
        at = p;
    }
}

impl Core {
    /// True if an `img` element waits for its load of `target`: it is in the lazy state, the page did not start
    /// this source for it, and the page does not have the image. An image that the page has shows at once, as the
    /// list of available images of the HTML Standard says.
    pub(crate) fn lazy_waits(&self, dom: &Dom, n: NodeId, target: &str) -> bool {
        dom.is_html(n, "img")
            && is_lazy(dom, n)
            && dom.element(n).is_some_and(|e| e.lazy_source.get() != self.image_number(target))
            && !self.has_image(target)
    }

    /// Starts the load of the source of a lazy `img` element. The element gets its `load` or `error` event. The load
    /// does not delay the `load` event of the document, as in Chrome.
    pub(crate) fn start_lazy_image(&mut self, dom: &Dom, n: NodeId) {
        let Some((target, _)) = self.element_source(dom, n) else { return };
        if let Some(e) = dom.element(n) {
            e.lazy_source.set(self.image_number(&target));
        }
        self.load_element_image(dom, n, &target, true);
        self.note_image(dom, n, Some(target), false);
    }

    /// A script changed the `loading` attribute of an `img` element. An element that waited and is now in the eager
    /// state starts its load ("lazy load resumption steps"). An element in the document also comes here through
    /// `Core::collect`; an element outside of the document comes only here.
    pub(crate) fn loading_changed(&mut self, dom: &Dom, n: NodeId) {
        let Some((target, _)) = self.element_source(dom, n) else { return };
        let waited = dom.element(n).is_some_and(|e| e.image_source.get() == 0);
        if waited && !self.lazy_waits(dom, n, &target) {
            self.start_lazy_image(dom, n);
        }
    }
}

impl Page {
    /// Starts the loads of the lazy elements of the current frame whose boxes came near the viewport. `pump` calls it
    /// after the update, so the layout is current.
    pub(crate) fn lazy_loads(&mut self) {
        let layout = self.c.layout_count;
        if !self.c.lazy.due(layout) {
            return;
        }
        let dom: &Dom = &self.dom;
        let (scroll, viewport) = (self.c.scroll, (self.c.viewport.width, self.c.viewport.height));
        // The lists are not roots of the collector: `collect` and `sync_frames` write them again after each change of
        // the tree, and the check reads only live nodes.
        let ready = |list: &[NodeId], name: &str| -> Vec<NodeId> {
            list.iter().copied().filter(|n| crate::dom::is_live(dom, *n) && dom.is_html(*n, name) && is_lazy(dom, *n) && near(dom, *n, scroll, viewport)).collect()
        };
        let images = ready(&self.c.lazy.images, "img");
        let frames = ready(&self.c.lazy.frames, "iframe");
        if !images.is_empty() {
            self.c.lazy.images.retain(|n| !images.contains(n));
            for n in images {
                self.c.start_lazy_image(&self.dom, n);
            }
            self.flush_requests();
        }
        for n in frames {
            self.start_lazy_frame(n);
        }
    }
}
