//! The paint of `-webkit-box-reflect`.

use super::*;
use crate::paint::{GroupMask, MaskLayer};
use crate::style::{Reflect, ReflectSide};

/// The largest number of items that the reflections of one display list add. A reflection in a reflection paints its
/// items four times, so the number grows exponentially with the depth.
const MAX_REFLECTED: usize = 20_000;

/// The matrix that puts the mirror image of `rect` at a side of it.
fn mirror(reflect: &Reflect, rect: &Rect) -> [f32; 6] {
    let offset = |size: f32| reflect.offset.resolve(size);
    match reflect.side {
        ReflectSide::Below => [1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * rect.bottom() + offset(rect.height)],
        ReflectSide::Above => [1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * rect.y - offset(rect.height)],
        ReflectSide::Right => [-1.0, 0.0, 0.0, 1.0, 2.0 * rect.right() + offset(rect.width), 0.0],
        ReflectSide::Left => [-1.0, 0.0, 0.0, 1.0, 2.0 * rect.x - offset(rect.width), 0.0],
    }
}

impl Builder<'_> {
    /// Takes the items before a box with a reflection away, until `end_reflect`.
    #[inline(never)]
    pub(super) fn start_reflect(&mut self) -> Vec<DisplayItem> {
        self.full();
        self.seen = 0;
        std::mem::take(&mut self.items)
    }

    /// Puts the mirror image of the items after `start_reflect` below them. `rect` is the border box, and `filters`
    /// are the filters of the box: the mirror image shows their result.
    #[inline(never)]
    pub(super) fn end_reflect(&mut self, outer: Vec<DisplayItem>, b: &BoxFrag, reflect: &Reflect, rect: Rect, bounds: Rect, filters: Vec<Filter>) {
        let group = |filters, mask| DisplayItem::PushEffect { bounds, opacity: 1.0, filters, blend: BlendMode::Normal, backdrop: None, mask };
        if !filters.is_empty() {
            self.items.insert(0, group(filters, None));
            self.seen += 1;
            self.items.push(DisplayItem::PopEffect);
        }
        // A few items can have many bytes, and each level makes a copy of them.
        let full = self.full();
        let mut inner = std::mem::replace(&mut self.items, outer);
        self.seen = self.items.len();
        self.reflected = self.reflected.saturating_add(inner.len());
        if self.reflected <= MAX_REFLECTED && !full {
            let masked = reflect.mask.source != BgImage::None;
            let layer = if masked { self.box_image_layer(b, &reflect.mask, rect) } else { Vec::new() };
            // A mask that covers nothing hides the mirror image.
            if !masked || !layer.is_empty() {
                self.items.push(DisplayItem::PushTransform { matrix: mirror(reflect, &rect) });
                if masked {
                    let layers = vec![MaskLayer { items: layer, luminance: false, composite: MaskComposite::Add }];
                    self.items.push(group(Vec::new(), Some(Box::new(GroupMask { layers }))));
                }
                self.items.extend(inner.iter().cloned());
                if masked {
                    self.items.push(DisplayItem::PopEffect);
                }
                self.items.push(DisplayItem::PopTransform);
            }
        }
        self.full();
        self.items.append(&mut inner);
        // `inner` is counted.
        self.seen = self.items.len();
    }

    /// The items of a mask with the parts of a border image.
    #[inline(never)]
    pub(super) fn box_image_layer(&mut self, b: &BoxFrag, image: &crate::style::BoxImage, rect: Rect) -> Vec<DisplayItem> {
        self.full();
        let outer = std::mem::take(&mut self.items);
        self.seen = 0;
        let parts = BoxImageRef { source: &image.source, slice: &image.slice, width: &image.width, outset: &image.outset, repeat: image.repeat };
        if let Some(image) = self.border_image(b, parts, rect) {
            self.paint_border_image(b, image, rect);
        }
        self.full();
        let items = std::mem::replace(&mut self.items, outer);
        self.seen = self.items.len();
        items
    }
}
