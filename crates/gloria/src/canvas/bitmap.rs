//! `ImageBitmap`, `OffscreenCanvas`, `ImageBitmapRenderingContext`, and the placeholder of an `OffscreenCanvas`
//! (docs/browser-design.md, section 6, "Canvas", "Bitmaps and canvases without an element").
//!
//! The bindings are in `crate::js::offscreen`. Each thing that holds pixels owns a part of the budget of the
//! canvases (`crate::budget::Charge`). The objects that share one list of pixels share one part.

use super::{Budget, Charge};
use gloria_js::{HostObject, Tracer, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The host data of an `ImageBitmap` object.
pub struct Bitmap {
    /// RGBA without premultiplied alpha. `None`: the bitmap is closed, or a transfer took its pixels.
    pub px: Option<Rc<Vec<u8>>>,
    pub width: u32,
    pub height: u32,
    /// The origin-clean flag: false if the pixels come from an image of another origin.
    pub clean: bool,
    /// The copies of a bitmap share the pixels and the part of the budget.
    pub charge: Option<Rc<Charge>>,
}

impl HostObject for Bitmap {
    fn trace(&self, _: &mut Tracer) {}
}

impl Bitmap {
    /// `close()`, and the end of a transfer: the bitmap has no pixels, and its size is 0.
    pub fn close(&mut self) {
        (self.px, self.charge) = (None, None);
        (self.width, self.height) = (0, 0);
    }
}

/// The state of an `OffscreenCanvas` object. The object itself is an event target; it keeps this state in a slot.
pub struct Offscreen {
    pub width: u32,
    pub height: u32,
    /// The context object, or `undefined`.
    pub context: Value,
    /// The placeholder `canvas` element shows the frames of this canvas.
    pub link: Option<Rc<Surface>>,
    /// True after a transfer took the canvas: each use throws.
    pub detached: bool,
}

impl HostObject for Offscreen {
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.context);
    }
}

/// The host data of an `ImageBitmapRenderingContext` object.
pub struct Renderer {
    /// The `canvas` element or the `OffscreenCanvas` object.
    pub canvas: Value,
    /// The output bitmap. `None`: transparent black with the size of the canvas.
    pub px: Option<Rc<Vec<u8>>>,
    pub width: u32,
    pub height: u32,
    pub clean: bool,
    pub charge: Option<Rc<Charge>>,
    /// A number that changes with each change of the output bitmap.
    pub version: u64,
    pub link: Option<Rc<Surface>>,
}

impl HostObject for Renderer {
    fn trace(&self, tracer: &mut Tracer) {
        tracer.mark(self.canvas);
    }
}

/// The host data of the object in the context slot of a `canvas` element after `transferControlToOffscreen()`.
pub struct Placeholder {
    pub surface: Rc<Surface>,
}

impl HostObject for Placeholder {
    fn trace(&self, _: &mut Tracer) {}
}

/// The frame that a placeholder shows.
pub struct Frame {
    pub px: Rc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    _charge: Charge,
}

/// The pixels of an `OffscreenCanvas` after a draw, before the end of the task.
struct Pending {
    px: Option<Rc<Vec<u8>>>,
    width: u32,
    height: u32,
    clean: bool,
}

/// The connection between a placeholder `canvas` element and its `OffscreenCanvas`. The two can be in two heaps:
/// the value has only bytes and numbers. The context of the `OffscreenCanvas` offers its pixels after each draw
/// (`offer`), and the page takes the last offer at the end of the task (`commit`).
pub struct Surface {
    frame: RefCell<Option<Frame>>,
    clean: Cell<bool>,
    version: Cell<u64>,
    held: Rc<Budget>,
    /// True if the document of the placeholder is a foreign document.
    foreign: bool,
    pending: RefCell<Option<Pending>>,
    /// True while the surface is in the list of the page of the surfaces with an offer.
    queued: Cell<bool>,
    /// True after `withdraw` removed an offer: the context makes the offer again.
    withdrawn: Cell<bool>,
    /// The worker whose global scope has the `OffscreenCanvas`. 0: a document has it.
    pub worker: Cell<u32>,
    /// True after the page had no memory for a frame, until the page wrote the warning.
    pub refused: Cell<bool>,
}

impl Surface {
    pub fn new(held: Rc<Budget>, foreign: bool) -> Rc<Surface> {
        Rc::new(Surface {
            frame: RefCell::new(None),
            clean: Cell::new(true),
            version: Cell::new(0),
            held,
            foreign,
            pending: RefCell::new(None),
            queued: Cell::new(false),
            withdrawn: Cell::new(false),
            worker: Cell::new(0),
            refused: Cell::new(false),
        })
    }

    /// The context has new pixels. The offer shares the pixels of the context and makes no copy. Returns true
    /// if the caller must put the surface into the list of the page.
    pub fn offer(&self, px: Option<Rc<Vec<u8>>>, width: u32, height: u32, clean: bool) -> bool {
        *self.pending.borrow_mut() = Some(Pending { px, width, height, clean });
        self.withdrawn.set(false);
        !self.queued.replace(true)
    }

    /// The context changes its pixels now: the offer goes away, so the change makes no copy of the pixels.
    pub fn withdraw(&self) {
        if self.pending.borrow_mut().take().is_some() {
            self.withdrawn.set(true);
        }
    }

    /// True if the context must make its offer again.
    pub fn wants_offer(&self) -> bool {
        self.withdrawn.get()
    }

    /// The end of a task: the offer becomes the frame of the placeholder. Returns true if the frame changed.
    pub fn commit(&self) -> bool {
        self.queued.set(false);
        let Some(pending) = self.pending.borrow_mut().take() else { return false };
        // The placeholder shows only the new frame, so the origin-clean flag follows the frame.
        self.clean.set(pending.clean);
        self.version.set(self.version.get() + 1);
        let Some(px) = pending.px else {
            *self.frame.borrow_mut() = None;
            return true;
        };
        // The old frame gives its bytes back first.
        *self.frame.borrow_mut() = None;
        match Charge::take(&self.held, px.len(), self.foreign) {
            Some(charge) => *self.frame.borrow_mut() = Some(Frame { px, width: pending.width, height: pending.height, _charge: charge }),
            None => self.refused.set(true),
        }
        true
    }

    /// The frame that the placeholder shows: the pixels, the width, and the height.
    pub fn shown(&self) -> Option<Shared> {
        self.frame.borrow().as_ref().map(|f| (f.px.clone(), f.width, f.height))
    }

    pub fn clean(&self) -> bool {
        self.clean.get()
    }

    pub fn version(&self) -> u64 {
        self.version.get()
    }
}

/// Pixels that more than one object can hold, with their width and their height.
pub type Shared = (Rc<Vec<u8>>, u32, u32);

/// The pixels of a bitmap for another object: the pixels, the origin-clean flag, and their part of the budget.
pub struct Owned {
    pub px: Rc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub clean: bool,
    pub charge: Rc<Charge>,
}

/// Makes the pixels of a bitmap from a part of an image.
///
/// `src` is the rectangle of the image (x, y, width, height in pixels of the image; the width and the height are
/// more than zero). It can be outside of the image: a pixel outside is transparent black. `size` is the width and
/// the height of the image, and `out_size` of the result. With `smooth`, a result of another size uses bilinear
/// interpolation; without it, the nearest pixel. `flip` turns the result upside down.
pub fn resample(px: &[u8], size: (u32, u32), src: [f64; 4], out_size: (u32, u32), smooth: bool, flip: bool) -> Vec<u8> {
    let (w, h, ow, oh) = (size.0 as usize, size.1 as usize, out_size.0 as usize, out_size.1 as usize);
    let mut out = vec![0u8; ow * oh * 4];
    if px.len() < w * h * 4 || w == 0 || h == 0 {
        return out;
    }
    let [sx, sy, sw, sh] = src;
    let exact = sx.fract() == 0.0 && sy.fract() == 0.0 && sw == ow as f64 && sh == oh as f64;
    let (kx, ky) = (sw / ow as f64, sh / oh as f64);
    for oy in 0..oh {
        let row = if flip { oh - 1 - oy } else { oy };
        let to = row * ow * 4;
        if exact {
            // A copy of the part of the line that is in the image.
            let y = sy as i64 + oy as i64;
            if y < 0 || y >= h as i64 {
                continue;
            }
            let (x0, x1) = ((sx as i64).clamp(0, w as i64), (sx as i64 + ow as i64).clamp(0, w as i64));
            if x1 > x0 {
                let from = (y as usize * w + x0 as usize) * 4;
                let at = to + (x0 - sx as i64) as usize * 4;
                let count = (x1 - x0) as usize * 4;
                out[at..at + count].copy_from_slice(&px[from..from + count]);
            }
            continue;
        }
        let v = sy + (oy as f64 + 0.5) * ky;
        if v < 0.0 || v >= h as f64 {
            continue;
        }
        for ox in 0..ow {
            let u = sx + (ox as f64 + 0.5) * kx;
            if u < 0.0 || u >= w as f64 {
                continue;
            }
            let at = to + ox * 4;
            if !smooth {
                let from = (v as usize * w + u as usize) * 4;
                out[at..at + 4].copy_from_slice(&px[from..from + 4]);
                continue;
            }
            // The four pixels around the point, with premultiplied alpha. A pixel at the edge of the image
            // counts two times.
            let (fx, fy) = ((u - 0.5).max(0.0), (v - 0.5).max(0.0));
            let (x0, y0) = ((fx as usize).min(w - 1), (fy as usize).min(h - 1));
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
            let mut sum = [0.0f64; 4];
            for (x, y, weight) in [(x0, y0, (1.0 - tx) * (1.0 - ty)), (x1, y0, tx * (1.0 - ty)), (x0, y1, (1.0 - tx) * ty), (x1, y1, tx * ty)] {
                let p = &px[(y * w + x) * 4..(y * w + x) * 4 + 4];
                let a = p[3] as f64 * weight;
                sum[0] += p[0] as f64 * a;
                sum[1] += p[1] as f64 * a;
                sum[2] += p[2] as f64 * a;
                sum[3] += a;
            }
            if sum[3] > 0.0 {
                let byte = |v: f64| (v + 0.5).clamp(0.0, 255.0) as u8;
                out[at..at + 4].copy_from_slice(&[byte(sum[0] / sum[3]), byte(sum[1] / sum[3]), byte(sum[2] / sum[3]), byte(sum[3])]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> Vec<u8> {
        // 2 by 2: red, green, blue, white.
        vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255]
    }

    #[test]
    fn a_part_of_the_same_size_is_a_copy() {
        let out = resample(&image(), (2, 2), [1.0, 0.0, 1.0, 2.0], (1, 2), true, false);
        assert_eq!(out, [0, 255, 0, 255, 255, 255, 255, 255]);
        // The part outside of the image is transparent black.
        let out = resample(&image(), (2, 2), [-1.0, 1.0, 2.0, 2.0], (2, 2), true, false);
        assert_eq!(out, [0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn flip_turns_the_lines() {
        let out = resample(&image(), (2, 2), [0.0, 0.0, 2.0, 2.0], (2, 2), true, true);
        assert_eq!(&out[..4], [0, 0, 255, 255]);
        assert_eq!(&out[8..12], [255, 0, 0, 255]);
    }

    #[test]
    fn a_larger_result_has_the_nearest_pixel_or_a_mix() {
        let out = resample(&image(), (2, 2), [0.0, 0.0, 2.0, 2.0], (4, 4), false, false);
        assert_eq!(&out[..8], [255, 0, 0, 255, 255, 0, 0, 255]);
        assert_eq!(&out[8..16], [0, 255, 0, 255, 0, 255, 0, 255]);
        let out = resample(&image(), (2, 2), [0.0, 0.0, 2.0, 2.0], (4, 4), true, false);
        // The second pixel of the first line is between red and green.
        assert!(out[4] > 150 && out[5] > 30 && out[5] < 100 && out[7] == 255, "{:?}", &out[4..8]);
    }

    #[test]
    fn an_offer_becomes_the_frame_at_the_commit() {
        let held = Rc::new(Budget::new(100, 100));
        let surface = Surface::new(held.clone(), false);
        let px = Rc::new(vec![7u8; 16]);
        assert!(surface.offer(Some(px.clone()), 2, 2, true));
        assert!(!surface.offer(Some(px.clone()), 2, 2, true), "the surface is in the list already");
        assert!(surface.shown().is_none());
        assert!(surface.commit());
        assert_eq!((surface.shown().map(|f| (f.1, f.2)), held.get(), surface.version()), (Some((2, 2)), 16, 1));
        // A withdrawn offer changes nothing, and the context makes it again.
        surface.offer(Some(px), 2, 2, false);
        surface.withdraw();
        assert!(surface.wants_offer());
        assert!(!surface.commit());
        assert!(surface.clean());
        // A frame that is larger than the budget does not show.
        surface.offer(Some(Rc::new(vec![0u8; 400])), 10, 10, true);
        assert!(surface.commit());
        assert!(surface.shown().is_none() && surface.refused.get());
        assert_eq!(held.get(), 0);
    }
}
